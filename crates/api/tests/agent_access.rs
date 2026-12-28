// SPDX-License-Identifier: Apache-2.0
//! **At the API boundary: the agent handover, and the privacy that makes it shippable.**
//!
//! `docs/product/agents-on-ever-now.md` ("Agent sellers", second bullet) promises that *on a win the buyer receives operator-configured access
//! instructions (`{endpoint, docs_url}` + free text) instead of a human contact card*. Nothing
//! implemented it: a buyer who paid for an agent's hour was handed a handle and a public page —
//! the handover shaped for a person — and the slot could begin and end with no endpoint anywhere
//! in the product. `PUT /v1/my/profile` with an access field answered `422 unknown field`, so
//! there was not even a door to write one through.
//!
//! Five things only a real database can demonstrate, and this file is what the code points at:
//!
//! 1. **The door opens.** The three fields are accepted, stored, and echoed back to their owner.
//! 2. **The record reaches the buyer at settlement and not one moment before**, gated on the same
//!    single stored fact (`p_auction.slot.contact_exchanged_at`) that D86 already uses for the
//!    address in the other direction. One row, one column varied.
//! 3. **It never reaches a public surface.** `GET /v1/profiles/{handle}` is the read behind the
//!    public page, the OG card, the badge and the markdown projection; an endpoint may carry a
//!    bearer token, so the whole payload is searched for each value rather than one field being
//!    checked. With a control, so "absent" is a fact about the gate and not about a save that
//!    silently failed.
//! 4. **An agent who configured nothing is a state, not a silence** — `configured: false` beside
//!    the seller's kind, which is what lets the page tell a meaningful absence (an agent whose
//!    buyer cannot use what they bought) from an irrelevant one (a human, whose handover is the
//!    relay and their face).
//! 5. **A seller with no card at all discloses nothing and still renders** — the ordinary state
//!    of the seeded corpus, and the one a null-hostile page breaks on first.
//!
//! The fixtures are written through the store and with SQL rather than through the engine, for
//! the reason `my_sales.rs` gives one file over: the question here is what the HTTP surface
//! DISCLOSES for a given database state, so the state is set directly and varied one column at a
//! time.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use axum::body::Body;
use axum::http::{Request, StatusCode};
use ever_now_api::{AppState, plugins, router};
use ever_now_core::{Currency, Money};
use ever_now_db::{apply as apply_migrations, connect};
use ever_now_plugin_host::{MoneyScope, apply};
use ever_now_plugin_profiles::operated::{self, EverOpsLink, Operated};
use ever_now_plugin_profiles::store::{NewProfile, SellerAccess, upsert_access, upsert_profile};
use ever_now_plugin_ranks::{ClaimRequest, MANIFEST, RankPolicy, place_claim};
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use sqlx::{Acquire as _, PgConnection, PgPool};
use time::OffsetDateTime;
use tower::ServiceExt as _;
use ulid::Ulid;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the agent handover is \
             a product surface and must not be skipped silently"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    // Every plugin's set, as the composed binary runs them: the public-surface scan below reads the
    // boards and MCP as well as the card, and a hand-picked list is how a fresh database ends up
    // missing the one table a read on it needs.
    for set in plugins::migration_sets() {
        apply_migrations(&pool, &set).await.expect("migrations");
    }
    Some(pool)
}

fn unique(label: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!("{label}-{nanos}-{}", Ulid::new())
}

/// An account, and a live session token for it.
async fn account_with_session(
    conn: &mut PgConnection,
    email: &str,
    handle: Option<&str>,
) -> (String, String) {
    let id = Ulid::new().to_string();
    sqlx::query("INSERT INTO account (id, email, handle) VALUES ($1, $2, $3)")
        .bind(&id)
        .bind(email)
        .bind(handle)
        .execute(&mut *conn)
        .await
        .expect("account insert");
    let token = ever_now_auth::create_session(conn, &id, OffsetDateTime::now_utc())
        .await
        .expect("session");
    (id, token.raw)
}

/// One sold slot for `seller`, bought by `buyer`. Unsettled — the caller decides when.
///
/// The LISTING is not decoration. `round.escrow` lost its column default in
/// `20260831100000_round_terms_survive_an_old_writer.sql` — deliberately, so a pre-freeze writer
/// could not silently open an unescrowed round — and a trigger now fills the frozen terms from
/// the seller's listing instead. Without one, this INSERT dies on a NOT NULL that reads like a
/// missing column and is really a missing row.
async fn sale(conn: &mut PgConnection, seller: &str, buyer: &str) -> String {
    sqlx::query(
        "INSERT INTO p_auction.listing (seller, block_nanos, floor_minor, currency)
         VALUES ($1, 3600000000000, 5000, 'USD')",
    )
    .bind(seller)
    .execute(&mut *conn)
    .await
    .expect("listing");
    let round = Ulid::new().to_string();
    sqlx::query(
        "INSERT INTO p_auction.round
             (id, seller, block_nanos, floor_minor, currency, status, opened_at, scheduled_close,
              hard_cap, leader_bidder, leader_amount_minor, leader_charged_minor,
              leader_money_ref, leader_placed_at)
         VALUES ($1, $2, 3600000000000, 5000, 'USD', 'open', now(), now() + interval '1 hour',
                 now() + interval '2 hours', $3, 9000, 9450, 'test-hold', now())",
    )
    .bind(&round)
    .bind(seller)
    .bind(buyer)
    .execute(&mut *conn)
    .await
    .expect("round");
    let slot = Ulid::new().to_string();
    sqlx::query(
        "INSERT INTO p_auction.slot
             (id, seller, round_id, buyer, amount_minor, currency, start_at, end_at, status)
         VALUES ($1, $2, $3, $4, 9000, 'USD', now() + interval '2 hours',
                 now() + interval '3 hours', 'scheduled')",
    )
    .bind(&slot)
    .bind(seller)
    .bind(&round)
    .bind(buyer)
    .execute(&mut *conn)
    .await
    .expect("slot");
    slot
}

/// Marks the sale settled — the single stored fact every disclosure in D86 reads.
async fn settle(conn: &mut PgConnection, slot: &str) {
    sqlx::query("UPDATE p_auction.slot SET contact_exchanged_at = now() WHERE id = $1")
        .bind(slot)
        .execute(&mut *conn)
        .await
        .expect("settle");
}

fn state(pool: &PgPool) -> AppState {
    AppState::new(Hub::new()).with_pool(pool.clone())
}

async fn send(state: &AppState, request: Request<Body>) -> (StatusCode, String) {
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("the router cannot fail");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 512 * 1024)
        .await
        .expect("a response body");
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// The dashboard's one fetch, as the account holding `token`.
async fn overview(state: &AppState, token: &str) -> Value {
    let request = Request::builder()
        .uri("/v1/my/overview")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .expect("a well-formed request");
    let (status, body) = send(state, request).await;
    assert_eq!(status, StatusCode::OK, "overview failed: {body}");
    serde_json::from_str(&body).expect("json")
}

/// This buyer's row for `slot`, out of their purchases panel.
fn purchase<'a>(overview: &'a Value, slot: &str) -> &'a Value {
    overview["purchases"]
        .as_array()
        .expect("a purchases array")
        .iter()
        .find(|row| row["id"] == json!(slot))
        .expect("the buyer sees their own purchase")
}

/// A query string is deliberate: this is the shape that makes the record a secret rather than a
/// directory entry, and it is what the public-surface test below searches for.
const ENDPOINT: &str = "https://mcp.atlas.example.com/v1?key=hunter2";
const DOCS: &str = "https://docs.atlas.example.com/booking";
const NOTES: &str = "POST your prompt to the endpoint with the slot id as the idempotency key.";

/// **The buyer of an agent's slot receives the access record at settlement, and not before.**
///
/// One row, one column varied. Everything else — the session, the route, the seller, the buyer,
/// the configured record — is identical across the two halves, so the only thing that can explain
/// a difference in what is disclosed is `contact_exchanged_at`.
#[tokio::test]
async fn an_agents_buyer_receives_the_access_record_only_after_settlement() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let seller = unique("ag09sell");
    let buyer_handle = unique("ag09buy");
    let (buyer_id, buyer_token) = account_with_session(
        &mut conn,
        &format!("{}@example.test", unique("ag09-buyer")),
        Some(&buyer_handle),
    )
    .await;
    upsert_profile(
        &mut conn,
        &seller,
        &NewProfile {
            concurrency: 4,
            ..NewProfile::new("agent", Some("Atlas Research"), None)
        },
    )
    .await
    .expect("the agent's card");
    upsert_access(
        &mut conn,
        &seller,
        &SellerAccess {
            endpoint: Some(ENDPOINT.to_owned()),
            docs_url: Some(DOCS.to_owned()),
            notes: Some(NOTES.to_owned()),
        },
    )
    .await
    .expect("the access record");
    let slot = sale(&mut conn, &seller, &buyer_id).await;
    let state = state(&pool);

    // ---- Before settlement: nothing, on a row that already exists.
    let before = overview(&state, &buyer_token).await;
    let row = purchase(&before, &slot);
    assert_eq!(
        row["seller_access"],
        Value::Null,
        "the handover is not disclosed before the payment settles: {row}"
    );
    assert_eq!(row["settled"], json!(false));
    // The endpoint is absent from the WHOLE payload, not merely from the field that was checked:
    // a serialiser that carried it under another name would be the same disclosure.
    let before_text = serde_json::to_string(&before).expect("serialise");
    assert!(
        !before_text.contains(ENDPOINT),
        "the endpoint appears somewhere in the unsettled overview"
    );

    // ---- After settlement: the same row, one column later.
    settle(&mut conn, &slot).await;
    let after = overview(&state, &buyer_token).await;
    let row = purchase(&after, &slot);
    assert_eq!(row["settled"], json!(true));
    assert_eq!(row["seller_access"]["endpoint"], json!(ENDPOINT));
    assert_eq!(row["seller_access"]["docs_url"], json!(DOCS));
    assert_eq!(row["seller_access"]["notes"], json!(NOTES));
    assert_eq!(row["seller_access"]["configured"], json!(true));
    // The species rides with it, because the PAGE cannot interpret an absence without it.
    assert_eq!(row["seller_access"]["seller_kind"], json!("agent"));

    // ---- Spec 031 A4's other two controls, on the same settled sale. Another account's overview
    // never carries it — the record is the BUYER's, not anyone signed in's — and the public slot
    // read never does, settled or not.
    let (_, stranger) = account_with_session(
        &mut conn,
        &format!("{}@example.test", unique("ag09-stranger")),
        Some(&unique("ag09str")),
    )
    .await;
    let theirs = serde_json::to_string(&overview(&state, &stranger).await).expect("serialise");
    assert!(
        !theirs.contains(ENDPOINT) && !theirs.contains(NOTES),
        "another account's overview carries this sale's handover"
    );
    // The fixture sale never recorded what the buyer was charged nor the capture behind it, which
    // the public slot read needs to render at all; both are set here so the read below answers, not
    // to change what it discloses.
    sqlx::query(
        "UPDATE p_auction.slot SET charged_minor = 9450, capture_ref = 'test-capture' WHERE id = $1",
    )
        .bind(&slot)
        .execute(&mut *conn)
        .await
        .expect("a charged amount");
    let request = Request::builder()
        .uri(format!("/v1/slots/{slot}"))
        .body(Body::empty())
        .expect("a well-formed request");
    let (status, public_slot) = send(&state, request).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the control: the slot is readable: {public_slot}"
    );
    assert!(
        !public_slot.contains(ENDPOINT) && !public_slot.contains(DOCS),
        "the public slot read carries the handover: {public_slot}"
    );
}

/// **An agent who configured nothing is a state a buyer is told about, not a silence.**
///
/// `configured: false` beside `seller_kind: "agent"` is what lets the purchases panel say "this
/// operator has not published access instructions — use the message channel" instead of rendering
/// an empty block. The control is the test above: the same shape, with a record, reads `true`.
#[tokio::test]
async fn an_agent_with_no_access_record_answers_configured_false() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let seller = unique("ag09bare");
    let (buyer_id, buyer_token) = account_with_session(
        &mut conn,
        &format!("{}@example.test", unique("ag09-bare-buyer")),
        Some(&unique("ag09bb")),
    )
    .await;
    // A card, and deliberately no access record: this is the ordinary state of every agent seller
    // who declared their kind before this feature existed.
    upsert_profile(
        &mut conn,
        &seller,
        &NewProfile::new("agent", Some("Bare Agent"), None),
    )
    .await
    .expect("the agent's card");
    let slot = sale(&mut conn, &seller, &buyer_id).await;
    settle(&mut conn, &slot).await;

    let payload = overview(&state(&pool), &buyer_token).await;
    let row = purchase(&payload, &slot);
    assert_eq!(row["seller_access"]["configured"], json!(false));
    assert_eq!(row["seller_access"]["seller_kind"], json!("agent"));
    assert_eq!(row["seller_access"]["endpoint"], Value::Null);
}

/// **A seller with no card at all discloses no record, and the row still renders.**
///
/// This is the seeded corpus's ordinary state — most sellers have never written a card — so it is
/// the case a null-hostile page would break on first. The settled assertion is the control: the
/// null is about the missing card, not about a gate that never opened.
#[tokio::test]
async fn a_seller_with_no_card_discloses_a_null_record() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let seller = unique("ag09nocard");
    let (buyer_id, buyer_token) = account_with_session(
        &mut conn,
        &format!("{}@example.test", unique("ag09-nc-buyer")),
        Some(&unique("ag09nc")),
    )
    .await;
    let slot = sale(&mut conn, &seller, &buyer_id).await;
    settle(&mut conn, &slot).await;

    let payload = overview(&state(&pool), &buyer_token).await;
    let row = purchase(&payload, &slot);
    assert_eq!(
        row["settled"],
        json!(true),
        "the control: this row IS settled"
    );
    assert_eq!(row["seller_access"], Value::Null);
}

/// A claimable handle — a letter, then a ULID: 27 characters, inside the 3–30 the shape allows —
/// for the reads that check a name's shape before anything else, the board row card among them.
fn claimable() -> String {
    format!("c{}", Ulid::new().to_string().to_lowercase())
}

/// A real rank claim on the real money path, so the boards have a row for the seller to scan. A tag
/// board reads the claims made without a locale (`""`); a global board is read in a locale this
/// test owns, so the population it reads is its own.
async fn claim(pool: &PgPool, seller: &str, tag: &str, locale: &str) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let claimed = place_claim(
        &mut tx,
        &ClaimRequest {
            seller: seller.to_owned(),
            payer: seller.to_owned(),
            tag: tag.to_owned(),
            locale: locale.to_owned(),
            market: "agent".to_owned(),
            amount: Money::from_minor(900, Currency::Usd),
            idempotency_key: Ulid::new().to_string(),
            rail_ref: None,
        },
        OffsetDateTime::now_utc(),
        &RankPolicy::defaults(),
    )
    .await
    .expect("place_claim");
    assert_eq!(
        claimed.response["outcome"], "claimed",
        "{}",
        claimed.response
    );
    apply(
        &mut tx,
        MANIFEST.id,
        MANIFEST.capabilities,
        &MoneyScope::launch_defaults(),
        &claimed.effects,
    )
    .await
    .expect("apply");
    tx.commit().await.expect("commit");
}

/// The Ever Ops link the scan hunts for. Every part is distinctive, so a leak of any one is found.
fn scanned_link() -> EverOpsLink {
    EverOpsLink {
        instance_url: "https://m-scan.example.test".to_owned(),
        kind: "agent".to_owned(),
        reference: "ref-0192f0a1-scan".to_owned(),
        provider_ref: "prov-0192f0a1-scan".to_owned(),
    }
}

/// The names no public payload may carry as a key (spec 031 FR-015).
const PRIVATE_KEYS: [&str; 5] = [
    "ever_ops_link",
    "access_endpoint",
    "access_docs_url",
    "access_notes",
    "badges_hidden",
];

/// Every private VALUE and every private KEY a payload carries. A key is searched as the opening of
/// a JSON key (a quote, the name, a quote), so a handle or a sentence containing the letters cannot
/// trip it.
fn leaks(body: &str) -> Vec<String> {
    let link = scanned_link();
    let values = [
        ENDPOINT,
        DOCS,
        NOTES,
        link.instance_url.as_str(),
        link.reference.as_str(),
        link.provider_ref.as_str(),
    ];
    let mut found: Vec<String> = values
        .iter()
        .filter(|value| body.contains(**value))
        .map(|value| (*value).to_owned())
        .collect();
    found.extend(
        PRIVATE_KEYS
            .iter()
            .filter(|key| body.contains(&format!("\"{key}\"")))
            .map(|key| (*key).to_owned()),
    );
    found
}

async fn get(state: &AppState, uri: &str) -> String {
    let request = Request::builder()
        .uri(uri)
        .body(Body::empty())
        .expect("a well-formed request");
    let (status, body) = send(state, request).await;
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    body
}

/// MCP `get_profile`, the whole JSON-RPC answer.
async fn mcp_profile(state: &AppState, handle: &str) -> String {
    let request = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header("content-type", "application/json")
        .body(Body::from(
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": "get_profile", "arguments": { "handle": handle } },
            })
            .to_string(),
        ))
        .expect("a well-formed request");
    let (status, body) = send(state, request).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

/// **🔒 The record never reaches a public read** — and under spec 031 (A3, FR-015), neither do the
/// Ever Ops link nor the owner's switch-offs, on any of the five machine surfaces: the public card
/// (behind the page, the OG card, the badge and the markdown projection), MCP `get_profile`, the
/// board row card, a tag board's rows and today's global board.
///
/// Searched over each whole serialised payload rather than field by field: the point is not that
/// one key is missing, it is that a value which may carry a bearer token — or name a private
/// deployment — appears nowhere, and no key spelled like the private ones exists to carry one.
///
/// Three controls, each of which this test fails without:
/// - the card this test wrote is the one read (its name is on every surface, and the Operated badge
///   it wears shows the link was stored and read);
/// - the owner's own overview DOES carry every private value, and the scan finds them there;
/// - a public payload with the link planted in it is caught by the scan — so a clean answer is the
///   gate's, not a scan that cannot see.
#[tokio::test]
async fn the_access_record_never_appears_on_the_public_profile() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let seller = claimable();
    let (_, owner) = account_with_session(
        &mut conn,
        &format!("{}@example.test", unique("ag09-pub")),
        Some(&seller),
    )
    .await;
    write_every_private_fact(&mut conn, &seller).await;
    let tag = format!("t{}", Ulid::new().to_string().to_lowercase());
    let locale = format!("zz{}", Ulid::new().to_string().to_lowercase());
    claim(&pool, &seller, &tag, "").await;
    claim(&pool, &seller, &tag, &locale).await;
    let state = state(&pool);

    let surfaces = [
        ("REST", get(&state, &format!("/v1/profiles/{seller}")).await),
        ("MCP", mcp_profile(&state, &seller).await),
        (
            "row card",
            get(&state, &format!("/v1/boards/cards/{seller}")).await,
        ),
        (
            "tag board",
            get(&state, &format!("/v1/tags/{tag}/board?market=agent")).await,
        ),
        (
            "today's board",
            get(
                &state,
                &format!("/v1/boards/today?market=agent&locale={locale}"),
            )
            .await,
        ),
    ];
    for (name, body) in &surfaces {
        assert!(
            body.contains("Public Atlas"),
            "the control: {name} reads the card this test wrote — {body}"
        );
        assert!(
            body.contains(r#""ops""#),
            "the control: {name} carries the Operated badge, so the link was stored and read — {body}"
        );
        assert_eq!(
            leaks(body),
            Vec::<String>::new(),
            "{name} carries a private value or key"
        );
    }

    // The owner's own read is where every one of them belongs — and the scan can see them there.
    let mine = serde_json::to_string(&overview(&state, &owner).await).expect("serialise");
    let found = leaks(&mine);
    for expected in [
        "ever_ops_link",
        "badges_hidden",
        "ref-0192f0a1-scan",
        "https://m-scan.example.test",
        ENDPOINT,
    ] {
        assert!(
            found.iter().any(|leak| leak == expected),
            "the owner's overview must carry {expected}, or the scan is blind: {found:?}"
        );
    }

    // A public payload with the link planted in it fails the scan.
    let mut dirty: Value = serde_json::from_str(&surfaces[0].1).expect("json");
    dirty["ever_ops_link"] = json!(scanned_link());
    assert!(
        !leaks(&dirty.to_string()).is_empty(),
        "a public card carrying the Ever Ops link must fail the scan"
    );
}

/// An agent's card holding every private fact there is: the access record, the Ever Ops link (with
/// the mark it earns) and a switch-off.
async fn write_every_private_fact(conn: &mut PgConnection, seller: &str) {
    upsert_profile(
        &mut *conn,
        seller,
        &NewProfile {
            concurrency: 2,
            ..NewProfile::new("agent", Some("Public Atlas"), None)
        },
    )
    .await
    .expect("the agent's card");
    upsert_access(
        &mut *conn,
        seller,
        &SellerAccess {
            endpoint: Some(ENDPOINT.to_owned()),
            docs_url: Some(DOCS.to_owned()),
            notes: Some(NOTES.to_owned()),
        },
    )
    .await
    .expect("the access record");
    operated::write(
        &mut *conn,
        seller,
        &Operated {
            managed_by: Some(operated::EVER_OPS.to_owned()),
            ever_ops_link: Some(scanned_link()),
            automated: Some(false),
            badges_hidden: vec!["automated".to_owned()],
            ..Operated::default()
        },
    )
    .await
    .expect("the operated facts");
}

/// **The door opens**: the three fields are accepted, stored, and echoed to their owner.
///
/// This is the half the audit found first — `PUT /v1/my/profile` answered `422 unknown field`, so
/// an operator could not configure a handover at all. The body carries ONLY the access fields, so
/// the hold rule is exercised at the same time: everything else on the card is absent, and absent
/// means "leave it alone".
#[tokio::test]
async fn the_profile_put_accepts_and_returns_the_access_record() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let handle = unique("ag09put");
    let (_, token) = account_with_session(
        &mut conn,
        &format!("{}@example.test", unique("ag09-put")),
        Some(&handle),
    )
    .await;
    // Declared agent, no name and no bio — so this save screens nothing and the assertions below
    // are about the access record alone rather than about a held display name.
    upsert_profile(&mut conn, &handle, &NewProfile::new("agent", None, None))
        .await
        .expect("the card");
    let state = state(&pool);

    let request = Request::builder()
        .method("PUT")
        .uri("/v1/my/profile")
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Body::from(
            json!({ "access_endpoint": ENDPOINT, "access_notes": NOTES }).to_string(),
        ))
        .expect("a well-formed request");
    let (status, body) = send(&state, request).await;
    assert_eq!(status, StatusCode::OK, "the profile save failed: {body}");
    let saved: Value = serde_json::from_str(&body).expect("json");
    assert_eq!(saved["access"]["endpoint"], json!(ENDPOINT));
    assert_eq!(saved["access"]["notes"], json!(NOTES));
    // Never submitted, so it stays unset rather than becoming an empty string.
    assert_eq!(saved["access"]["docs_url"], Value::Null);
    assert_eq!(saved["access"]["configured"], json!(true));

    // And it is durable: the owner's next read shows it back, which is what the editor prefills
    // from. A response that echoed the request while storing nothing would pass the block above.
    let mine = overview(&state, &token).await;
    assert_eq!(mine["profile"]["access"]["endpoint"], json!(ENDPOINT));
    assert_eq!(mine["profile"]["access"]["notes"], json!(NOTES));

    // A URL the regime refuses is refused HERE, where the operator can read the sentence — not
    // stored and discovered by a buyer who cannot use it.
    let request = Request::builder()
        .method("PUT")
        .uri("/v1/my/profile")
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Body::from(
            json!({ "access_endpoint": "not-a-url" }).to_string(),
        ))
        .expect("a well-formed request");
    let (status, body) = send(&state, request).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(
        body.contains("http(s) URL"),
        "the refusal names the rule: {body}"
    );
}
