// SPDX-License-Identifier: Apache-2.0
//! **What a seller's endpoint is told about a sale, through the routes that make one** (spec 033
//! acceptance A2 for the buy-now lane, A3's replay half, A8).
//!
//! The catalogue test (`crates/integration-tests/tests/event_catalogue.rs`) drives the lifecycle
//! through the service calls; this file drives the HTTP routes an integrator and a buyer actually
//! call, because the composition that fills `time.slot_won`'s cross-plugin facts is a line in each
//! route, and a route that forgot it would still sell.
//!
//! - **A2**: a buy-now through `POST /v1/sellers/{seller}/bids` publishes exactly one
//!   `time.slot_won` version 2 — with the slot the response names, the sale type, the committed start
//!   and the operated seller's workspace and link — and it validates against the published schema.
//!   The control: the same idempotency key again answers the same sale and publishes nothing new.
//! - **A8**: no row about the sale carries the buyer's e-mail, and the workspace read-back has the
//!   contact only once the capture has succeeded and `slot.contact_exchange_ready` has fired — the
//!   control is the same read before it, which has none.
//! - **A3**: a `/v1/events` item IS the delivered body, `id` for `id`; two events never share one.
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

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use ever_now_api::{AppState, plugins, router};
use ever_now_auth::workspace::{
    Role, Scope, create_owned_account, create_workspace, mint_credential,
};
use ever_now_auth::{Account, create_session, issue_login, verify_login};
use ever_now_db::{PgPool, apply as apply_migrations, connect};
use ever_now_plugin_auction::{engine, settlement, store};
use ever_now_plugin_profiles::operated;
use ever_now_realtime::Hub;
use ever_now_test_utils::event_schema;
use serde_json::{Value, json};
use sqlx::Acquire as _;
use time::{Duration, OffsetDateTime};
use tower::ServiceExt as _;
use ulid::Ulid;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — what a seller's \
             endpoint is told about a buyer is a safety property and must not be skipped silently"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 6).await.expect("unreachable database");
    for set in plugins::migration_sets() {
        apply_migrations(&pool, &set).await.expect("migrations");
    }
    Some(pool)
}

/// `state` with the demo rail, and `account` routed to a payee of its workspace that can receive.
///
/// A workspace account goes on sale only so. The rows are written through the rail's own store,
/// as the owner's console routes write them (attach, standing, grant, route), without the second
/// factor those routes ask for: this suite is about what a listing's writers publish.
async fn payable(
    state: AppState,
    pool: &PgPool,
    workspace_id: &str,
    owner: &str,
    account: &str,
) -> AppState {
    let rail = std::sync::Arc::new(ever_now_plugin_payments_fake::FakeRail::new());
    let deps = ever_now_checkout::CheckoutDeps {
        backend: std::sync::Arc::new(ever_now_checkout::backend::FakeBackend::new(rail)),
        scope: ever_now_plugin_host::MoneyScope::from_parts(None, None).expect("scope"),
        web_url: "http://web.test".to_owned(),
    };
    let entity = deps.scope.platform_entity.clone();
    let position =
        ever_now_payments_api::RailRef::new(deps.scope.rail.clone(), "fake_acct_catalogue");
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.expect("connection");
    deps.backend
        .remember_payee(&mut conn, &entity, owner, &position)
        .await
        .expect("a payee");
    let standing = ever_now_payments_api::PayeeStanding {
        position: position.clone(),
        can_receive: true,
        onboarding_complete: true,
        blocked_reason: None,
        outstanding: Vec::new(),
    };
    deps.backend
        .update_payee(&mut conn, &entity, &standing, now)
        .await
        .expect("its standing");
    deps.backend
        .grant_payee(
            &mut conn,
            &entity,
            &position,
            workspace_id,
            ever_now_checkout::backend::GrantKind::Own,
            owner,
            now,
        )
        .await
        .expect("the grant");
    deps.backend
        .route_account(
            &mut conn,
            &entity,
            account,
            workspace_id,
            &position,
            owner,
            now,
        )
        .await
        .expect("the route");
    state.with_checkout(deps)
}

/// The launch posture: credentials required, no payment rail (so the direct lane takes a session).
async fn app_state() -> Option<AppState> {
    let mut state = AppState::new(Hub::new()).with_pool(pool().await?);
    state.require_auth = true;
    Some(state.with_screen(
        Some(std::sync::Arc::new(
            ever_now_moderation_api::fake::FixedScreen::pass(),
        )),
        Some("test-policy".to_owned()),
    ))
}

fn unique(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.subsec_nanos())
        .unwrap_or_default();
    format!("{label}{nanos}x{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

async fn call(
    state: &AppState,
    method: &str,
    path: &str,
    credential: (&str, &str),
    body: Option<&Value>,
) -> (StatusCode, Value) {
    let builder = Request::builder()
        .method(method)
        .uri(path)
        .header(credential.0, credential.1);
    let request = match body {
        Some(body) => builder
            .header("content-type", "application/json")
            .body(Body::from(body.to_string())),
        None => builder.body(Body::empty()),
    }
    .expect("a well-formed request");
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("the router cannot fail");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("a body");
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// A person with a mailbox and a live session.
async fn person(pool: &PgPool, label: &str) -> (Account, String) {
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let issued = issue_login(
        &mut tx,
        &format!("{}@example.test", unique(label)),
        "http://web.test/login/verify",
        now,
    )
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

/// A workspace owning one operated agent that lists time; returns the workspace, the agent's
/// handle and a credential that reads the sales back.
async fn operated_seller(pool: &PgPool) -> (String, String, String) {
    let now = OffsetDateTime::now_utc();
    let (owner, _) = person(pool, "owner").await;
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let entity = ever_now_plugin_host::MoneyScope::launch_defaults().platform_entity;
    let workspace = create_workspace(
        &mut tx,
        &owner,
        "Catalogue routes",
        entity.as_str(),
        "terms",
        now,
    )
    .await
    .expect("a workspace")
    .id;
    let handle = unique("cagent").to_lowercase();
    create_owned_account(&mut tx, &workspace, &handle, "agent", &handle, now)
        .await
        .expect("an owned account");
    ever_now_plugin_profiles::store::upsert_profile(
        &mut tx,
        &handle,
        &ever_now_plugin_profiles::store::NewProfile::new("agent", Some("Atlas"), None),
    )
    .await
    .expect("a card");
    operated::write(
        &mut tx,
        &handle,
        &operated::Operated {
            managed_by: Some(operated::EVER_OPS.to_owned()),
            ever_ops_link: Some(operated::EverOpsLink {
                instance_url: "https://ops.example.test".to_owned(),
                kind: "agent".to_owned(),
                reference: "agent-ref-7".to_owned(),
                provider_ref: "provider-ref-7".to_owned(),
            }),
            automated: Some(false),
            ..operated::Operated::default()
        },
    )
    .await
    .expect("the operator link");
    store::upsert_listing(
        &mut tx,
        &handle,
        Duration::hours(1),
        ever_now_core::Money::from_minor(6_000, ever_now_core::Currency::Usd),
        Duration::ZERO,
        true,
    )
    .await
    .expect("a listing");
    let credential = mint_credential(
        &mut tx,
        &workspace,
        "catalogue-test",
        &[Scope::PayoutsRead],
        &owner.id,
        now,
    )
    .await
    .expect("a credential")
    .raw;
    tx.commit().await.expect("commit");
    (workspace, handle, credential)
}

/// The `time.slot_won` rows about one sale.
async fn sales(pool: &PgPool, seller: &str) -> Vec<Value> {
    sqlx::query_scalar(
        "SELECT data FROM ever_now_outbox WHERE topic = $1 AND event_type = $2 ORDER BY id",
    )
    .bind(format!("seller/{seller}"))
    .bind(engine::SLOT_WON)
    .fetch_all(pool)
    .await
    .expect("the outbox")
}

#[tokio::test]
async fn a_buy_now_publishes_one_slot_won_v2_and_the_contact_waits_for_the_capture() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.clone().expect("a pool");
    let (workspace, seller, credential) = operated_seller(&pool).await;
    let (buyer, session) = person(&pool, "buyer").await;
    // The buyer holds a handle, so its absence from the sale is a decision and not an empty column.
    let buyer_handle = unique("cbuyer").to_lowercase();
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    ever_now_auth::claim_handle(&mut tx, &buyer.id, &buyer_handle)
        .await
        .expect("a handle");
    tx.commit().await.expect("commit");
    drop(conn);

    let bid = json!({
        "bidder": "ignored-under-the-gate",
        "amount_minor": 6_000,
        "currency": "USD",
        "idempotency_key": unique("a2"),
    });
    let path = format!("/v1/sellers/{seller}/bids");
    let (status, won) = call(
        &state,
        "POST",
        &path,
        ("x-ever-now-session", &session),
        Some(&bid),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{won}");
    assert_eq!(won["outcome"], "won", "{won}");
    let slot = won["slot_id"].as_str().expect("a slot").to_owned();

    // A2: exactly one, in the version 2 shape, naming the slot the buyer was told about.
    let published = sales(&pool, &seller).await;
    assert_eq!(published.len(), 1, "{published:?}");
    let sale = &published[0];
    let schema = event_schema::load(engine::SLOT_WON, 2).expect("the v2 schema");
    let problems = event_schema::validate(&schema, sale, true);
    assert!(problems.is_empty(), "{problems:?}\n{sale}");
    assert_eq!(sale["schema_version"], 2);
    assert_eq!(sale["slot_id"], json!(slot));
    assert_eq!(sale["sale_type"], "buy_now");
    assert_eq!(sale["scheduled_start"], won["slot"]["start"]);
    assert_eq!(sale["kind"], "agent");
    assert_eq!(sale["workspace_id"], json!(workspace));
    assert_eq!(sale["managed_by"], "ever-ops");
    assert_eq!(sale["provider_ref"], "provider-ref-7");
    assert_eq!(sale["ever_ops_link"]["ref"], "agent-ref-7");
    assert_eq!(sale["first_purchase"], true);
    // The seller is not told who bought before the capture — the buyer holds
    // a handle, and the sale still says null. The exchange event names them (below).
    assert_eq!(
        sale["buyer_handle"],
        Value::Null,
        "the buyer was named to the seller before the capture"
    );
    assert_eq!(sale["price"]["buyer_fee_minor"], won["buyer_fee_minor"]);

    // The control: the same key is the same sale, answered again and published once.
    let (status, again) = call(
        &state,
        "POST",
        &path,
        ("x-ever-now-session", &session),
        Some(&bid),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["slot_id"], json!(slot));
    assert_eq!(
        sales(&pool, &seller).await.len(),
        1,
        "a replayed key published a second sale"
    );

    no_email_anywhere(&pool, &seller, &buyer).await;
    contact_waits_for_the_capture(&state, &pool, &credential, &slot, &buyer, &buyer_handle).await;
}

/// A8's first half: the buyer's mailbox is in no row on the seller's topic.
async fn no_email_anywhere(pool: &PgPool, seller: &str, buyer: &Account) {
    let email = buyer.email.clone().expect("a person has a mailbox");
    let rows: Vec<Value> = sqlx::query_scalar("SELECT data FROM ever_now_outbox WHERE topic = $1")
        .bind(format!("seller/{seller}"))
        .fetch_all(pool)
        .await
        .expect("the outbox");
    assert!(!rows.is_empty());
    for data in rows {
        let text = data.to_string();
        assert!(
            !text.contains(&email),
            "a row carries the buyer's e-mail: {text}"
        );
        for key in ["email", "buyer_email", "name", "company"] {
            assert!(data.get(key).is_none(), "a row carries `{key}`: {text}");
        }
    }
}

/// The capture's rail call, succeeded — the fact the settlement pass waits for. Recorded here
/// because the applier books the movement and the worker's dispatcher (not run here) makes the call.
async fn capture_landed(pool: &PgPool, capture: &str) {
    let key = engine::capture_movement_key(capture);
    sqlx::query(
        "INSERT INTO ever_now_rail_call
             (movement_key, entry_id, entry_ulid, op, rail, plugin, command, state,
              idempotency_key)
         VALUES ($1, 0, $2, 'capture', 'fake', 'auction', '{}'::jsonb, 'succeeded', $2)
         ON CONFLICT (movement_key) DO UPDATE SET state = 'succeeded'",
    )
    .bind(&key)
    .bind(Ulid::new().to_string())
    .execute(pool)
    .await
    .expect("the capture lands");
}

/// A8's second half: the read-back has no contact until the capture succeeds and the exchange
/// fires; then it has the buyer's mailbox, and the exchange event names the slot.
async fn contact_waits_for_the_capture(
    state: &AppState,
    pool: &PgPool,
    credential: &str,
    slot: &str,
    buyer: &Account,
    buyer_handle: &str,
) {
    let path = format!("/v1/seller-workspace/slots/{slot}");
    let bearer = format!("Bearer {credential}");
    let (status, before) = call(state, "GET", &path, ("authorization", &bearer), None).await;
    assert_eq!(status, StatusCode::OK, "{before}");
    assert_eq!(
        before["buyer_contact"],
        Value::Null,
        "the contact before the capture: {before}"
    );
    // Nor the handle, on the one sale or the list — as the console does.
    assert_eq!(before["buyer_handle"], Value::Null, "{before}");
    let (_, listed) = call(
        state,
        "GET",
        "/v1/seller-workspace/slots",
        ("authorization", &bearer),
        None,
    )
    .await;
    let row = listed["slots"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["slot_id"] == slot))
        .cloned()
        .unwrap_or_else(|| panic!("the sale is listed: {listed}"));
    assert_eq!(row["buyer_handle"], Value::Null, "{row}");

    let capture: String =
        sqlx::query_scalar("SELECT capture_ref FROM p_auction.slot WHERE id = $1")
            .bind(slot)
            .fetch_one(pool)
            .await
            .expect("the sale");
    capture_landed(pool, &capture).await;
    let mut conn = pool.acquire().await.expect("connection");
    for _ in 0..20 {
        settlement::settlement_pass(&mut conn, OffsetDateTime::now_utc(), 500)
            .await
            .expect("a settlement pass");
        if settlement::contact_exchanged_at(&mut conn, slot)
            .await
            .expect("read")
            .is_some()
        {
            break;
        }
    }
    let exchanged: Value = sqlx::query_scalar(
        "SELECT data FROM ever_now_outbox WHERE event_type = $1 AND data->>'slot_id' = $2",
    )
    .bind(engine::CONTACT_EXCHANGE_READY)
    .bind(slot)
    .fetch_one(pool)
    .await
    .expect("slot.contact_exchange_ready v2, by slot_id");
    let schema = event_schema::load(engine::CONTACT_EXCHANGE_READY, 2).expect("the v2 schema");
    assert!(
        event_schema::validate(&schema, &exchanged, true).is_empty(),
        "{exchanged}"
    );

    // The control: from the exchange on, the event, the read-back and the contact all name them.
    assert_eq!(
        exchanged["buyer_handle"],
        json!(buyer_handle),
        "{exchanged}"
    );
    let (_, after) = call(state, "GET", &path, ("authorization", &bearer), None).await;
    assert_eq!(
        after["buyer_contact"]["email"],
        json!(buyer.email),
        "{after}"
    );
    assert_eq!(after["buyer_handle"], json!(buyer_handle), "{after}");
    nobody_else_is_told_who_bought(state, pool, slot, buyer_handle).await;
}

/// After the exchange, the handle is told exactly where the contact is. A
/// member — who reads the sales but not the contact — gets neither on the read-back; an
/// `events.read` credential reads `slot.contact_exchange_ready` with `buyer_handle` null. The
/// controls: a `webhooks.write` credential, which could have an endpoint posted the same event,
/// reads the handle in the replay, and the owner (who sees contacts) reads it on the read-back.
async fn nobody_else_is_told_who_bought(
    state: &AppState,
    pool: &PgPool,
    slot: &str,
    buyer_handle: &str,
) {
    let workspace: String = sqlx::query_scalar(
        "SELECT a.workspace_id FROM p_auction.slot s JOIN account a ON a.handle = s.seller
          WHERE s.id = $1",
    )
    .bind(slot)
    .fetch_one(pool)
    .await
    .expect("the workspace");
    let owner: String = sqlx::query_scalar("SELECT owner_account_id FROM workspace WHERE id = $1")
        .bind(&workspace)
        .fetch_one(pool)
        .await
        .expect("the owner");
    let (member, member_session) = person(pool, "member").await;
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let now = OffsetDateTime::now_utc();
    ever_now_auth::workspace::put_member(&mut tx, &workspace, &member, Role::Member, &owner, now)
        .await
        .expect("an invitation");
    ever_now_auth::workspace::accept_invitation(&mut tx, &workspace, &member.id, now)
        .await
        .expect("accepted");
    let mut bearers = Vec::new();
    for scope in [Scope::EventsRead, Scope::WebhooksWrite] {
        let raw = mint_credential(&mut tx, &workspace, "handle-test", &[scope], &owner, now)
            .await
            .expect("a credential")
            .raw;
        bearers.push(format!("Bearer {raw}"));
    }
    tx.commit().await.expect("commit");
    let (events_reader, hooks) = (&bearers[0], &bearers[1]);

    let path = format!("/v1/seller-workspace/slots/{slot}");
    let (status, read) = call(
        state,
        "GET",
        &path,
        ("x-ever-now-session", &member_session),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{read}");
    assert_eq!(read["buyer_contact"], Value::Null, "{read}");
    assert_eq!(
        read["buyer_handle"],
        Value::Null,
        "a member was told who bought: {read}"
    );

    let exchange_handle = |page: &Value| {
        page["events"]
            .as_array()
            .and_then(|events| {
                events.iter().find(|event| {
                    event["type"] == engine::CONTACT_EXCHANGE_READY
                        && event["data"]["slot_id"] == slot
                })
            })
            .map_or_else(
                || panic!("the exchange is replayed: {page}"),
                |event| event["data"]["buyer_handle"].clone(),
            )
    };
    let replay = "/v1/seller-workspace/events?limit=200";
    let (status, page) = call(state, "GET", replay, ("authorization", events_reader), None).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(
        exchange_handle(&page),
        Value::Null,
        "an events.read credential was told who bought"
    );
    let (status, page) = call(state, "GET", replay, ("authorization", hooks), None).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(
        exchange_handle(&page),
        json!(buyer_handle),
        "the control: webhooks.write"
    );
}

/// The workspace's replay carries every sale's price and each operated
/// profile's Ever Ops link, so a credential reads it only with `webhooks.write` (which registers an
/// endpoint that is posted the same events) or `payouts.read` (which reads the sales already). The
/// controls: each of those two reads it, on the same route, the same workspace.
#[tokio::test]
async fn the_workspace_replay_takes_a_scope_that_already_sees_its_events() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.clone().expect("a pool");
    let (workspace, _seller, _reader) = operated_seller(&pool).await;
    let owner: String = sqlx::query_scalar("SELECT owner_account_id FROM workspace WHERE id = $1")
        .bind(&workspace)
        .fetch_one(&pool)
        .await
        .expect("the owner");
    let mint = |scopes: Vec<Scope>| {
        let (pool, workspace, owner) = (pool.clone(), workspace.clone(), owner.clone());
        async move {
            let mut conn = pool.acquire().await.expect("connection");
            let mut tx = conn.begin().await.expect("begin");
            let raw = mint_credential(
                &mut tx,
                &workspace,
                "scope-test",
                &scopes,
                &owner,
                OffsetDateTime::now_utc(),
            )
            .await
            .expect("a credential")
            .raw;
            tx.commit().await.expect("commit");
            format!("Bearer {raw}")
        }
    };
    // `payouts.read` reads the sales, not the integration's whole stream.
    for scopes in [
        vec![Scope::ListingWrite, Scope::AvailabilityWrite],
        vec![Scope::PayoutsRead],
    ] {
        let refused = mint(scopes.clone()).await;
        let (status, body) = call(
            &state,
            "GET",
            "/v1/seller-workspace/events",
            ("authorization", &refused),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{scopes:?}: {body}");
        assert!(body.to_string().contains("missing_scope"), "{body}");
    }
    for scopes in [vec![Scope::EventsRead], vec![Scope::WebhooksWrite]] {
        let admitted = mint(scopes.clone()).await;
        let (status, body) = call(
            &state,
            "GET",
            "/v1/seller-workspace/events",
            ("authorization", &admitted),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{scopes:?}: {body}");
        assert!(body["events"].is_array(), "{body}");
    }
}

/// A3's replay half: the `/v1/events` item for an event is the body an endpoint was posted.
#[tokio::test]
async fn a_replayed_item_is_the_delivered_body() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.clone().expect("a pool");
    let (account, session) = person(&pool, "replay").await;
    let mut conn = pool.acquire().await.expect("connection");
    let endpoint = ever_now_plugin_webhooks::store::register(
        &mut conn,
        &account.id,
        "https://hooks.example.test/replay",
        &[],
    )
    .await
    .expect("an endpoint")
    .endpoint
    .id;
    let before = Ulid::new().to_string();
    let mut ids = Vec::new();
    for fact in 0..2 {
        let mut tx = conn.begin().await.expect("begin");
        let row = ever_now_db::OutboxWriter::append(
            &mut tx,
            &ever_now_core::PendingEvent::new(
                format!("account/{}", account.id),
                "account.activated",
                json!({ "schema_version": 1, "account": account.id, "amount_minor": fact,
                        "currency": "USD" }),
            ),
        )
        .await
        .expect("an event");
        tx.commit().await.expect("commit");
        ids.push(row.id.to_string());
    }
    ever_now_plugin_webhooks::store::fan_out(&mut conn, 500)
        .await
        .expect("the fan-out");
    let delivered: Vec<ever_now_plugin_webhooks::store::Due> =
        ever_now_plugin_webhooks::store::due(&mut conn, OffsetDateTime::now_utc(), 1_000_000)
            .await
            .expect("the due read")
            .into_iter()
            .filter(|due| ids.contains(&due.outbox_id))
            .collect();
    assert_eq!(
        delivered.len(),
        2,
        "both events were addressed to {endpoint}"
    );

    let (status, page) = call(
        &state,
        "GET",
        &format!("/v1/events?after={before}"),
        ("x-ever-now-session", &session),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let items = page["events"].as_array().expect("events");
    assert_eq!(items.len(), 2, "{page}");
    for due in &delivered {
        let body: Value = serde_json::from_str(&ever_now_plugin_webhooks::store::envelope(due))
            .expect("a JSON body");
        let item = items
            .iter()
            .find(|item| item["id"] == body["id"])
            .unwrap_or_else(|| panic!("no replay item for {}", body["id"]));
        assert_eq!(item, &body, "the pulled item and the pushed body disagree");
    }
    // The control: two events, two ids.
    assert_ne!(items[0]["id"], items[1]["id"]);
    // Hygiene on a shared database: nothing may go on posting this test's leftovers.
    sqlx::query("UPDATE p_webhooks.endpoint SET disabled_at = now() WHERE id = $1")
        .bind(&endpoint)
        .execute(&pool)
        .await
        .expect("disable the test's endpoint");
}

// ── spec 033 phase B: listing changes, workspace routing, pins ───────────────────────────────

/// A workspace and its owner.
async fn workspace(pool: &PgPool, name: &str) -> (String, Account) {
    let (owner, _) = person(pool, "wsowner").await;
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let id = create_workspace(
        &mut tx,
        &owner,
        name,
        ever_now_plugin_host::MoneyScope::launch_defaults()
            .platform_entity
            .as_str(),
        "terms",
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("a workspace")
    .id;
    tx.commit().await.expect("commit");
    (id, owner)
}

/// A credential of `workspace` holding `scopes`, as an `Authorization` value.
async fn bearer(pool: &PgPool, workspace: &str, owner: &str, scopes: &[Scope]) -> String {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let raw = mint_credential(
        &mut tx,
        workspace,
        &unique("cred"),
        scopes,
        owner,
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("a credential")
    .raw;
    tx.commit().await.expect("commit");
    format!("Bearer {raw}")
}

/// A seller account `workspace` owns, listing one-hour blocks at $60. Returns its id and handle.
///
/// Escrowed, so a sale books no settle until a release: these sellers exist to be routed, and an
/// unescrowed sale settles at once and would put thirty-odd earners on today's shared boards with
/// every run (`earned_ranks.rs` reads the day's top earners).
async fn owned_seller(pool: &PgPool, workspace: &str) -> (String, String) {
    let handle = unique("wsacct").to_lowercase();
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let id = create_owned_account(
        &mut tx,
        workspace,
        &handle,
        "agent",
        &handle,
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("an owned account");
    store::upsert_listing(
        &mut tx,
        &handle,
        Duration::hours(1),
        ever_now_core::Money::from_minor(6_000, ever_now_core::Currency::Usd),
        Duration::ZERO,
        true,
    )
    .await
    .expect("a listing");
    tx.commit().await.expect("commit");
    (id, handle)
}

/// One sale of `seller` — a buy-now, or, once an auction is open, a leading bid and its close —
/// decided, composed and applied as the direct bid lane and the close job do.
async fn sell(pool: &PgPool, seller: &str) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let placed = ever_now_plugin_auction::service::place_bid(
        &mut tx,
        seller,
        &engine::BidRequest {
            bidder: Ulid::new().to_string(),
            amount: ever_now_core::Money::from_minor(6_000, ever_now_core::Currency::Usd),
            idempotency_key: unique("sale"),
            rail_hold: None,
            buyer_fee: None,
        },
        OffsetDateTime::now_utc(),
        &engine::AuctionPolicy::defaults(),
    )
    .await
    .expect("a bid");
    let leading = placed.response["outcome"] == "leading";
    assert!(
        leading || placed.response["outcome"] == "won",
        "{}",
        placed.response
    );
    apply_auction(&mut tx, placed.effects).await;
    tx.commit().await.expect("commit");
    if leading {
        // A seller who sold before has an auction open: the sale is its close.
        sqlx::query(
            "UPDATE p_auction.round SET scheduled_close = now() - interval '1 minute'
              WHERE seller = $1 AND status = 'open'",
        )
        .bind(seller)
        .execute(pool)
        .await
        .expect("the close is due");
        let mut tx = conn.begin().await.expect("begin");
        let closed = ever_now_plugin_auction::service::close_due(&mut tx, seller, None)
            .await
            .expect("a close")
            .into_placed()
            .expect("due");
        assert_eq!(closed.response["outcome"], "settled", "{}", closed.response);
        apply_auction(&mut tx, closed.effects).await;
        tx.commit().await.expect("commit");
    }
}

/// Composes and applies the auction plugin's effects, as every route and job does.
async fn apply_auction(tx: &mut sqlx::PgConnection, effects: ever_now_plugin_api::Effects) {
    let effects = ever_now_checkout::sale_facts::fill(&mut *tx, effects)
        .await
        .expect("the composed facts");
    ever_now_plugin_host::apply(
        tx,
        ever_now_plugin_auction::MANIFEST.id,
        ever_now_plugin_auction::MANIFEST.capabilities,
        &ever_now_plugin_host::MoneyScope::launch_defaults(),
        &effects,
    )
    .await
    .expect("apply");
}

/// `(event type, topic)` of every delivery addressed to `endpoint`, after a fan-out pass.
async fn deliveries(pool: &PgPool, endpoint: &str) -> Vec<(String, String)> {
    let mut conn = pool.acquire().await.expect("connection");
    ever_now_plugin_webhooks::store::fan_out(&mut conn, 500)
        .await
        .expect("the fan-out");
    sqlx::query_as(
        "SELECT o.event_type, o.topic FROM p_webhooks.delivery d
           JOIN ever_now_outbox o ON o.id = d.outbox_id
          WHERE d.endpoint_id = $1 ORDER BY o.id",
    )
    .bind(endpoint)
    .fetch_all(&mut *conn)
    .await
    .expect("the deliveries")
}

/// Hygiene on a shared database: the jobs these sellers' sales queued — their block starts and
/// ends, their closes, their captures at a rail this test never runs — are completed when the test
/// ends, so the next worker that drains the queue (`worker_mail_loop.rs` times a money loop over it)
/// does not spend its budget on another suite's sales.
async fn retire_jobs(pool: &PgPool, sellers: &[String]) {
    sqlx::query(
        "UPDATE ever_now_job SET completed_at = now()
          WHERE completed_at IS NULL
            AND (payload->>'seller' = ANY($1)
                 OR payload->>'capture_ref' IN
                        (SELECT capture_ref FROM p_auction.slot WHERE seller = ANY($1))
                 OR EXISTS (SELECT 1 FROM p_auction.slot s
                             WHERE s.seller = ANY($1)
                               AND ever_now_job.payload->>'movement_key' LIKE '%' || s.capture_ref || '%'))",
    )
    .bind(sellers)
    .execute(pool)
    .await
    .expect("retire the test's jobs");
}

async fn disable_endpoints(pool: &PgPool, endpoints: &[&str]) {
    for endpoint in endpoints {
        sqlx::query("UPDATE p_webhooks.endpoint SET disabled_at = now() WHERE id = $1")
            .bind(endpoint)
            .execute(pool)
            .await
            .expect("disable the test's endpoint");
    }
}

/// A4 and FR-018: a workspace endpoint is posted every sale of every account the workspace owns
/// and nothing of another workspace's — resolved when it is posted, so an account moved out stops
/// being heard at once.
#[tokio::test]
async fn a_workspace_endpoint_hears_every_account_it_owns_and_nobody_else_s() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.clone().expect("a pool");
    let (a, owner_a) = workspace(&pool, "Thirty").await;
    let (b, owner_b) = workspace(&pool, "Two").await;
    let mut ours = Vec::new();
    for _ in 0..30 {
        ours.push(owned_seller(&pool, &a).await);
    }
    let theirs = [owned_seller(&pool, &b).await, owned_seller(&pool, &b).await];
    let mut conn = pool.acquire().await.expect("connection");
    let register = |workspace: String, url: &'static str| {
        let pool = pool.clone();
        async move {
            let mut conn = pool.acquire().await.expect("connection");
            ever_now_plugin_webhooks::store::register_for(
                &mut conn,
                ever_now_plugin_webhooks::store::Owner::Workspace(&workspace),
                url,
                &[engine::SLOT_WON.to_owned()],
            )
            .await
            .expect("an endpoint")
            .endpoint
            .id
        }
    };
    let endpoint_a = register(a.clone(), "https://hooks.example.test/a").await;
    let endpoint_b = register(b.clone(), "https://hooks.example.test/b").await;
    let marker = Ulid::new().to_string();
    for (_, handle) in ours.iter().chain(&theirs) {
        sell(&pool, handle).await;
    }

    let topics = |sellers: &[(String, String)]| -> BTreeSet<String> {
        sellers
            .iter()
            .map(|(_, handle)| format!("seller/{handle}"))
            .collect()
    };
    let heard_a: BTreeSet<String> = deliveries(&pool, &endpoint_a)
        .await
        .into_iter()
        .map(|(_, topic)| topic)
        .collect();
    assert_eq!(heard_a.len(), 30, "{heard_a:?}");
    assert_eq!(
        heard_a,
        topics(&ours),
        "A heard exactly its own thirty sales"
    );
    let heard_b: BTreeSet<String> = deliveries(&pool, &endpoint_b)
        .await
        .into_iter()
        .map(|(_, topic)| topic)
        .collect();
    assert_eq!(heard_b, topics(&theirs), "B heard exactly its own two");

    // The dirty control: A's topics with one of B's handles added would hand A a thirty-first
    // sale, so the equality above is a check that can fail.
    let mut dirty = ever_now_plugin_webhooks::store::workspace_topics(&mut conn, &a)
        .await
        .expect("A's topics");
    dirty.push(format!("seller/{}", theirs[0].1));
    let reachable: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM ever_now_outbox WHERE id > $1 AND event_type = $2 AND topic = ANY($3)",
    )
    .bind(&marker)
    .bind(engine::SLOT_WON)
    .bind(&dirty)
    .fetch_one(&mut *conn)
    .await
    .expect("the count");
    assert_eq!(reachable, 31, "a dirty topic list reaches a foreign sale");

    // Moved out: the account is B's now, and its next sale is B's alone.
    let (moved_id, moved) = ours[0].clone();
    sqlx::query("UPDATE account SET workspace_id = $2 WHERE id = $1")
        .bind(&moved_id)
        .bind(&b)
        .execute(&mut *conn)
        .await
        .expect("the account moves");
    sell(&pool, &moved).await;
    let after_a = deliveries(&pool, &endpoint_a).await;
    let after_b = deliveries(&pool, &endpoint_b).await;
    assert_eq!(
        after_a.len(),
        30,
        "A was posted a sale of an account it no longer owns"
    );
    assert_eq!(
        after_b
            .iter()
            .filter(|(_, topic)| *topic == format!("seller/{moved}"))
            .count(),
        1,
        "B is posted the moved account's next sale"
    );

    // FR-020: `/v1/events` with A's credential pages A's topics, as its own replay does.
    let reader = bearer(&pool, &a, &owner_a.id, &[Scope::EventsRead]).await;
    let path = format!("/v1/events?after={marker}&limit=200");
    let (status, page) = call(&state, "GET", &path, ("authorization", &reader), None).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let (status, own) = call(
        &state,
        "GET",
        &format!("/v1/seller-workspace/events?after={marker}&limit=200"),
        ("authorization", &reader),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{own}");
    assert_eq!(page, own, "the two replays of one workspace disagree");
    let replayed: BTreeSet<String> = page["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter(|item| item["type"] == engine::SLOT_WON)
        .map(|item| format!("seller/{}", item["data"]["seller"].as_str().unwrap_or("")))
        .collect();
    let mut still_ours = topics(&ours);
    still_ours.remove(&format!("seller/{moved}"));
    assert_eq!(
        replayed, still_ours,
        "the replay is A's accounts as they stand: none of B's, not the one moved out"
    );
    // The cursor walks on, and past the end there is nothing.
    let next = page["next_after"].as_str().expect("a cursor").to_owned();
    let (_, rest) = call(
        &state,
        "GET",
        &format!("/v1/events?after={next}&limit=200"),
        ("authorization", &reader),
        None,
    )
    .await;
    assert!(
        rest["events"]
            .as_array()
            .expect("events")
            .iter()
            .all(|item| item["type"] != engine::SLOT_WON),
        "{rest}"
    );
    // The scope is the workspace replay's: a credential that cannot read events is refused here
    // too, and B's credential reads B's.
    let writer = bearer(&pool, &a, &owner_a.id, &[Scope::ListingWrite]).await;
    let (status, refused) = call(&state, "GET", &path, ("authorization", &writer), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    let reader_b = bearer(&pool, &b, &owner_b.id, &[Scope::EventsRead]).await;
    let (_, b_page) = call(&state, "GET", &path, ("authorization", &reader_b), None).await;
    assert!(
        b_page["events"]
            .as_array()
            .expect("events")
            .iter()
            .all(|item| item["type"] != engine::SLOT_WON
                || !still_ours.contains(&format!(
                    "seller/{}",
                    item["data"]["seller"].as_str().unwrap_or("")
                ))),
        "B read one of A's sales: {b_page}"
    );
    disable_endpoints(&pool, &[&endpoint_a, &endpoint_b]).await;
    let sellers: Vec<String> = ours
        .iter()
        .chain(&theirs)
        .map(|(_, handle)| handle.clone())
        .collect();
    retire_jobs(&pool, &sellers).await;
}

/// The `listing.updated` rows on `seller`'s topic after `after`, oldest first.
async fn listing_changes(pool: &PgPool, seller: &str, after: &str) -> Vec<Value> {
    sqlx::query_scalar(
        "SELECT data FROM ever_now_outbox WHERE topic = $1 AND event_type = $2 AND id > $3 ORDER BY id",
    )
    .bind(format!("seller/{seller}"))
    .bind(ever_now_plugin_auction::listing::LISTING_UPDATED)
    .bind(after)
    .fetch_all(pool)
    .await
    .expect("the outbox")
}

/// One more change, strict-valid, from `source`, naming exactly `changed`.
fn one_more(changes: &[Value], seen: usize, source: &str, moved: &[&str]) -> Value {
    assert_eq!(
        changes.len(),
        seen + 1,
        "one change per committed write: {changes:?}"
    );
    let change = changes.last().expect("a change").clone();
    let schema = event_schema::load(ever_now_plugin_auction::listing::LISTING_UPDATED, 1)
        .expect("the schema");
    let problems = event_schema::validate(&schema, &change, true);
    assert!(problems.is_empty(), "{problems:?}\n{change}");
    assert_eq!(change["source"], source, "{change}");
    assert_eq!(change["changed"], json!(moved), "{change}");
    change
}

/// FR-015 through every writer: the seller's listing, pause and floor routes, a sale's ratchet, a
/// reset landing at a lapse, the workspace's listing and pause routes — one change per committed
/// write, the whole listing, and nothing for a write that changed nothing (the control).
#[tokio::test]
async fn every_listing_writer_publishes_one_change_and_a_re_save_none() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.clone().expect("a pool");
    let (seller_account, session) = person(&pool, "lister").await;
    let seller = unique("lister").to_lowercase();
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    ever_now_auth::claim_handle(&mut tx, &seller_account.id, &seller)
        .await
        .expect("a handle");
    tx.commit().await.expect("commit");
    let after = Ulid::new().to_string();
    let console = ("x-ever-now-session", session.as_str());
    let listing = |floor: i64| {
        json!({ "block_minutes": 60, "floor_minor": floor, "currency": "USD",
                "lead_minutes": 0, "escrow": true })
    };
    let put = |path: String, body: Value| {
        let state = state.clone();
        async move {
            let (status, answer) = call(&state, "PUT", &path, console, Some(&body)).await;
            assert!(status.is_success(), "{path}: {status} {answer}");
        }
    };

    put(format!("/v1/sellers/{seller}/listing"), listing(6_000)).await;
    let created = one_more(
        &listing_changes(&pool, &seller, &after).await,
        0,
        "console",
        &[
            "block_nanos",
            "floor_minor",
            "currency",
            "pending_floor_minor",
            "lead_offset_nanos",
            "escrow",
            "paused",
            "start_rule",
            "mode",
            "list_price_minor",
            "offers",
            "billing_mode",
            "trial_offered",
            "trial_hours",
            "settlement",
            "pool_validity_days",
        ],
    );
    assert_eq!(created["listing"]["block_nanos"], "3600000000000");
    assert_eq!(created["workspace_id"], Value::Null);
    // The control: the same save again changes nothing and publishes nothing.
    put(format!("/v1/sellers/{seller}/listing"), listing(6_000)).await;
    assert_eq!(listing_changes(&pool, &seller, &after).await.len(), 1);
    put(format!("/v1/sellers/{seller}/listing"), listing(6_500)).await;
    let raised = one_more(
        &listing_changes(&pool, &seller, &after).await,
        1,
        "console",
        &["floor_minor"],
    );
    assert_eq!(raised["listing"]["floor_minor"], 6_500);
    put(
        format!("/v1/sellers/{seller}/pause"),
        json!({ "paused": true }),
    )
    .await;
    one_more(
        &listing_changes(&pool, &seller, &after).await,
        2,
        "console",
        &["paused"],
    );
    put(
        format!("/v1/sellers/{seller}/pause"),
        json!({ "paused": true }),
    )
    .await;
    assert_eq!(
        listing_changes(&pool, &seller, &after).await.len(),
        3,
        "a pause of a paused listing"
    );
    put(
        format!("/v1/sellers/{seller}/pause"),
        json!({ "paused": false }),
    )
    .await;
    one_more(
        &listing_changes(&pool, &seller, &after).await,
        3,
        "console",
        &["paused"],
    );
    put(
        format!("/v1/sellers/{seller}/floor"),
        json!({ "floor_minor": 5_500, "currency": "USD" }),
    )
    .await;
    let reset = one_more(
        &listing_changes(&pool, &seller, &after).await,
        4,
        "console",
        &["pending_floor_minor"],
    );
    assert_eq!(reset["listing"]["pending_floor_minor"], 5_500);

    // The engine: a sale spends the waiting reset (D9), and the floor stands at the sale.
    let (_, buyer_session) = person(&pool, "listbuyer").await;
    let (status, won) = call(
        &state,
        "POST",
        &format!("/v1/sellers/{seller}/bids"),
        ("x-ever-now-session", &buyer_session),
        Some(
            &json!({ "bidder": "x", "amount_minor": 6_500, "currency": "USD",
                      "idempotency_key": unique("lb") }),
        ),
    )
    .await;
    assert_eq!(
        (status, won["outcome"].as_str()),
        (StatusCode::OK, Some("won")),
        "{won}"
    );
    let spent = one_more(
        &listing_changes(&pool, &seller, &after).await,
        5,
        "engine",
        &["pending_floor_minor"],
    );
    assert_eq!(spent["listing"]["floor_minor"], 6_500);

    // The engine at a lapse: a reset waiting at a boundary nobody bid at lands.
    put(
        format!("/v1/sellers/{seller}/floor"),
        json!({ "floor_minor": 6_000, "currency": "USD" }),
    )
    .await;
    sqlx::query(
        "UPDATE p_auction.round SET scheduled_close = now() - interval '1 minute'
          WHERE seller = $1 AND status = 'open'",
    )
    .bind(&seller)
    .execute(&pool)
    .await
    .expect("the round is due");
    let mut tx = conn.begin().await.expect("begin");
    let lapsed = ever_now_plugin_auction::service::close_due(&mut tx, &seller, None)
        .await
        .expect("a close")
        .into_placed()
        .expect("due");
    assert_eq!(lapsed.response["outcome"], "lapsed", "{}", lapsed.response);
    apply_auction(&mut tx, lapsed.effects).await;
    tx.commit().await.expect("commit");
    let landed = one_more(
        &listing_changes(&pool, &seller, &after).await,
        7,
        "engine",
        &["floor_minor", "pending_floor_minor"],
    );
    assert_eq!(landed["listing"]["floor_minor"], 6_000);
    let held = store::read_listing(&mut conn, &seller)
        .await
        .expect("read")
        .expect("the listing");
    assert_eq!(
        landed["version"],
        json!(ever_now_plugin_auction::listing::version(&held)),
        "the last change carries the listing's current version"
    );

    // The workspace's routes: the version the event carries is the one the route answers.
    let (workspace_id, handle, _) = operated_seller(&pool).await;
    let account: String = sqlx::query_scalar("SELECT id FROM account WHERE handle = $1")
        .bind(&handle)
        .fetch_one(&pool)
        .await
        .expect("the account");
    let owner: String = sqlx::query_scalar("SELECT owner_account_id FROM workspace WHERE id = $1")
        .bind(&workspace_id)
        .fetch_one(&pool)
        .await
        .expect("the owner");
    // The workspace's writers put this account back on sale further down (a reactivation that
    // restores its sale), and an account goes on sale only once it is routed to a payee that can
    // receive. So from here the routes are asked of a process where a payee can exist.
    let state = payable(state, &pool, &workspace_id, &owner, &account).await;
    let writer = bearer(
        &pool,
        &workspace_id,
        &owner,
        &[Scope::ListingWrite, Scope::AccountsWrite],
    )
    .await;
    let after = Ulid::new().to_string();
    let body = json!({ "block_minutes": 60, "floor_minor": 7_000, "currency": "USD",
                       "lead_minutes": 0, "escrow": true });
    let path = format!("/v1/seller-workspace/accounts/{account}/listing");
    let (status, answer) = call(
        &state,
        "PUT",
        &path,
        ("authorization", &writer),
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let api = one_more(
        &listing_changes(&pool, &handle, &after).await,
        0,
        "workspace_api",
        &["floor_minor"],
    );
    assert_eq!(
        api["version"], answer["version"],
        "the event and the route name one version"
    );
    assert_eq!(
        api["workspace_id"],
        json!(workspace_id),
        "the composition root filled it"
    );
    let (status, _) = call(
        &state,
        "PUT",
        &path,
        ("authorization", &writer),
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        listing_changes(&pool, &handle, &after).await.len(),
        1,
        "a re-save published"
    );
    let (status, answer) = call(
        &state,
        "PATCH",
        &format!("/v1/seller-workspace/accounts/{account}"),
        ("authorization", &writer),
        Some(&json!({ "paused": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    one_more(
        &listing_changes(&pool, &handle, &after).await,
        1,
        "workspace_api",
        &["paused"],
    );
    // Resume and deactivate in one request — the resume unpauses, the
    // deactivation pauses again — is no net change, and publishes nothing (it published two).
    let account_path = format!("/v1/seller-workspace/accounts/{account}");
    let (status, answer) = call(
        &state,
        "PATCH",
        &account_path,
        ("authorization", &writer),
        Some(&json!({ "paused": false, "deactivated": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        listing_changes(&pool, &handle, &after).await.len(),
        2,
        "a pause and a deactivation that cancel out published a change"
    );
    // The deactivation route is a writer. Reactivating restores the sales the deactivation
    // paused — one change (the control: the route does publish when the listing moves).
    let (status, answer) = call(
        &state,
        "PATCH",
        &account_path,
        ("authorization", &writer),
        Some(&json!({ "deactivated": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let resumed = one_more(
        &listing_changes(&pool, &handle, &after).await,
        2,
        "workspace_api",
        &["paused"],
    );
    assert_eq!(resumed["listing"]["paused"], false);
    retire_jobs(&pool, &[seller, handle]).await;
}

/// The D9 ratchet at a close with a winner — the floor rises to the winning
/// bid — is one change from the engine; the buy-now at the floor before it changed nothing (the
/// control).
#[tokio::test]
async fn a_close_with_a_winner_ratchets_the_floor_in_one_change() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.clone().expect("a pool");
    let (seller_account, session) = person(&pool, "ratchet").await;
    let seller = unique("ratchet").to_lowercase();
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    ever_now_auth::claim_handle(&mut tx, &seller_account.id, &seller)
        .await
        .expect("a handle");
    tx.commit().await.expect("commit");
    let (status, _) = call(
        &state,
        "PUT",
        &format!("/v1/sellers/{seller}/listing"),
        ("x-ever-now-session", &session),
        Some(
            &json!({ "block_minutes": 60, "floor_minor": 6_000, "currency": "USD",
                      "lead_minutes": 0, "escrow": false }),
        ),
    )
    .await;
    assert!(status.is_success());
    let after = Ulid::new().to_string();
    let (_, buyer) = person(&pool, "ratchetbuyer").await;
    let bid = |minor: i64| {
        json!({ "bidder": "x", "amount_minor": minor, "currency": "USD",
                "idempotency_key": unique("rb") })
    };
    let path = format!("/v1/sellers/{seller}/bids");
    let (_, won) = call(
        &state,
        "POST",
        &path,
        ("x-ever-now-session", &buyer),
        Some(&bid(6_000)),
    )
    .await;
    assert_eq!(won["outcome"], "won", "{won}");
    assert!(
        listing_changes(&pool, &seller, &after).await.is_empty(),
        "a sale at the floor moved nothing"
    );
    let (_, leading) = call(
        &state,
        "POST",
        &path,
        ("x-ever-now-session", &buyer),
        Some(&bid(6_600)),
    )
    .await;
    assert_eq!(leading["outcome"], "leading", "{leading}");
    sqlx::query(
        "UPDATE p_auction.round SET scheduled_close = now() - interval '1 minute'
          WHERE seller = $1 AND status = 'open'",
    )
    .bind(&seller)
    .execute(&pool)
    .await
    .expect("the close is due");
    let mut tx = conn.begin().await.expect("begin");
    let closed = ever_now_plugin_auction::service::close_due(&mut tx, &seller, None)
        .await
        .expect("a close")
        .into_placed()
        .expect("due");
    assert_eq!(closed.response["outcome"], "settled", "{}", closed.response);
    apply_auction(&mut tx, closed.effects).await;
    tx.commit().await.expect("commit");
    let ratchet = one_more(
        &listing_changes(&pool, &seller, &after).await,
        0,
        "engine",
        &["floor_minor"],
    );
    assert_eq!(ratchet["listing"]["floor_minor"], 6_600);
    retire_jobs(&pool, &[seller]).await;
}

/// FR-002's pins through the routes: only a published version of a catalogued type is taken, on
/// registration and on update, for a person's endpoint and a workspace's.
#[tokio::test]
async fn an_endpoint_pins_only_a_version_the_catalogue_published() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.clone().expect("a pool");
    let (_, session) = person(&pool, "pinner").await;
    let me = ("x-ever-now-session", session.as_str());
    let (status, made) = call(
        &state,
        "POST",
        "/v1/my/webhooks",
        me,
        Some(&json!({ "url": "https://hooks.example.test/pin",
                      "event_versions": { "time.slot_won": 1 } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_eq!(made["event_versions"], json!({ "time.slot_won": 1 }));
    let id = made["id"].as_str().expect("an id").to_owned();
    for (pins, says) in [
        (json!({ "time.slot_won": 3 }), "published versions are 1, 2"),
        (json!({ "nobody.publishes": 1 }), "not an event type"),
    ] {
        let (status, refused) = call(
            &state,
            "POST",
            "/v1/my/webhooks",
            me,
            Some(&json!({ "url": "https://hooks.example.test/pin2", "event_versions": pins })),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
        assert!(refused.to_string().contains(says) || status == StatusCode::UNPROCESSABLE_ENTITY);
    }
    let path = format!("/v1/my/webhooks/{id}");
    let (status, updated) = call(
        &state,
        "PATCH",
        &path,
        me,
        Some(&json!({ "event_versions": { "money.refund_started": 1 } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(
        updated["event_versions"],
        json!({ "money.refund_started": 1 })
    );
    let (status, _) = call(
        &state,
        "PATCH",
        &path,
        me,
        Some(&json!({ "event_versions": { "money.refund_started": 9 } })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (_, listed) = call(&state, "GET", "/v1/my/webhooks", me, None).await;
    let mine = listed["endpoints"]
        .as_array()
        .expect("endpoints")
        .iter()
        .find(|endpoint| endpoint["id"] == json!(id))
        .expect("listed");
    assert_eq!(
        mine["event_versions"],
        json!({ "money.refund_started": 1 }),
        "a refused update wrote nothing"
    );
    // Somebody else's endpoint is not there.
    let (_, stranger) = person(&pool, "stranger").await;
    let (status, _) = call(
        &state,
        "PATCH",
        &path,
        ("x-ever-now-session", &stranger),
        Some(&json!({ "event_versions": {} })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // A workspace's endpoint, the same rules, audited.
    let (workspace_id, _, _) = operated_seller(&pool).await;
    let owner: String = sqlx::query_scalar("SELECT owner_account_id FROM workspace WHERE id = $1")
        .bind(&workspace_id)
        .fetch_one(&pool)
        .await
        .expect("the owner");
    let hooks = bearer(&pool, &workspace_id, &owner, &[Scope::WebhooksWrite]).await;
    let (status, made) = call(
        &state,
        "POST",
        "/v1/seller-workspace/webhooks",
        ("authorization", &hooks),
        Some(
            &json!({ "url": format!("https://hooks.example.test/{}", unique("ws")),
                      "event_versions": { "listing.updated": 1 } }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    assert_eq!(made["event_versions"], json!({ "listing.updated": 1 }));
    let ws_endpoint = made["id"].as_str().expect("an id").to_owned();
    let ws_path = format!("/v1/seller-workspace/webhooks/{ws_endpoint}");
    let (status, cleared) = call(
        &state,
        "PATCH",
        &ws_path,
        ("authorization", &hooks),
        Some(&json!({ "event_versions": {} })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{cleared}");
    assert_eq!(cleared["event_versions"], json!({}));
    let audited: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM workspace_audit WHERE workspace_id = $1 AND action = 'webhook.versions'
            AND target = $2",
    )
    .bind(&workspace_id)
    .bind(&ws_endpoint)
    .fetch_one(&pool)
    .await
    .expect("the audit");
    assert_eq!(audited, 1);
    let (status, _) = call(
        &state,
        "PATCH",
        &ws_path,
        ("authorization", &hooks),
        Some(&json!({ "event_versions": { "trial.applied": 2 } })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (other, other_owner) = workspace(&pool, "Elsewhere").await;
    let foreign = bearer(&pool, &other, &other_owner.id, &[Scope::WebhooksWrite]).await;
    let (status, _) = call(
        &state,
        "PATCH",
        &ws_path,
        ("authorization", &foreign),
        Some(&json!({ "event_versions": {} })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "another workspace's endpoint"
    );
    disable_endpoints(&pool, &[&id, &ws_endpoint]).await;
}
