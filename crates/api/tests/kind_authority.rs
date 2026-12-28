// SPDX-License-Identifier: Apache-2.0
//! **What a seller IS: who may say it, who may change it, and where it must appear (D54, D62).**
//!
//! Two halves of one rule, and neither is worth anything without the other:
//!
//! 1. **Disclosure** — the seller's kind reaches the payload every purchase surface reads, for a
//!    seller with a card AND for one without. `board::seller_cards` falls back to the segment a
//!    claim was paid into; if `kind` reached only that BOARD projection and not the PROFILE one, a
//!    card-less seller — the entire seeded corpus — would have no kind on their own page, and
//!    sellers on the **agents** board would render `"provider":{"@type":"Person"}` there.
//! 2. **Authority** — `PUT /v1/my/profile` may not move it. The write-once rule existed and was
//!    judged against the card alone, so the population above — who had declared nothing on a card
//!    and everything on a board — could send one request and change species.
//!
//! Every absence assertion here carries a control, because "the API refuses this" is worth nothing
//! without "and accepts the neighbouring thing", and "the payload says agent" is worth nothing
//! without a human seller whose payload says otherwise on the same run.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::atomic::{AtomicU64, Ordering};

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use ever_now_api::{AppState, plugins, router};
use ever_now_auth::{claim_handle, create_session, issue_login, verify_login};
use ever_now_db::{PgPool, apply as apply_migrations, connect};
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use sqlx::Acquire as _;
use time::OffsetDateTime;
use tower::ServiceExt as _;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — a public disclosure is under test"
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

/// The launch posture (D77), with the screen passing so a held submission cannot be mistaken for
/// one of this file's own refusals.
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
        .map(|elapsed| elapsed.as_nanos() % 1_000_000_000)
        .unwrap_or_default();
    format!("{label}-{nanos}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

fn build(method: &str, path: &str, token: Option<&str>, payload: Option<&Value>) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some(token) = token {
        builder = builder.header("x-ever-now-session", token);
    }
    match payload {
        Some(payload) => builder
            .header("content-type", "application/json")
            .body(Body::from(payload.to_string())),
        None => builder.body(Body::empty()),
    }
    .expect("a well-formed request")
}

async fn send(state: &AppState, request: Request<Body>) -> (StatusCode, String) {
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("the router cannot fail");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 256 * 1024)
        .await
        .expect("a response body");
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// An account holding a freshly-claimed handle, and its session.
async fn seller(state: &AppState, label: &str) -> (String, String) {
    let pool = state.pool.as_ref().expect("a pool");
    let now = OffsetDateTime::now_utc();
    let handle = unique(label);
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    let issued = issue_login(
        &mut tx,
        &format!("{handle}@example.test"),
        "http://web.test/login/verify",
        now,
    )
    .await
    .expect("a login");
    let account = verify_login(&mut tx, &issued.raw, now)
        .await
        .expect("a verification");
    claim_handle(&mut tx, &account.id, &handle)
        .await
        .expect("a handle");
    let session = create_session(&mut tx, &account.id, now)
        .await
        .expect("a session");
    tx.commit().await.expect("commit");
    (handle, session.raw)
}

/// The listing that makes `/v1/sellers/{handle}/market` answer at all.
async fn list_time(state: &AppState, token: &str, handle: &str) {
    let (status, body) = send(
        state,
        build(
            "PUT",
            &format!("/v1/sellers/{handle}/listing"),
            Some(token),
            Some(&json!({
                "block_minutes": 60,
                "floor_minor": 6_000,
                "currency": "USD",
                "lead_minutes": 0,
                "escrow": false,
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
}

/// Buys rank on a board — the act that makes Ever Now state a species in public.
async fn claim(
    state: &AppState,
    token: &str,
    seller: &str,
    tag: &str,
    market: &str,
    amount_minor: i64,
) {
    let (status, body) = send(
        state,
        build(
            "POST",
            &format!("/v1/tags/{tag}/claims"),
            Some(token),
            Some(&json!({
                "seller": seller,
                "amount_minor": amount_minor,
                "currency": "USD",
                "market": market,
                "locale": "",
                "idempotency_key": unique("claim"),
            })),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "claiming the {market} board: {body}"
    );
}

async fn market_payload(state: &AppState, handle: &str) -> Value {
    let (status, body) = send(
        state,
        build("GET", &format!("/v1/sellers/{handle}/market"), None, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_str(&body).expect("json")
}

async fn save_profile(state: &AppState, token: &str, body: &Value) -> (StatusCode, String) {
    send(
        state,
        build("PUT", "/v1/my/profile", Some(token), Some(body)),
    )
    .await
}

// ─── 1. disclosure ────────────────────────────────────────────────────────────────────────────

/// **The market payload states the kind for a seller who never wrote a card.**
///
/// This is the measured defect, at the seam where it lives. The page, the markdown twin and the
/// JSON-LD all read the species off this payload when there is no profile card, and there was no
/// species on it — so all three defaulted to "human" for sellers the boards were badging as
/// agents.
#[tokio::test]
async fn the_market_payload_discloses_a_cardless_sellers_kind_from_the_board_it_ranks_on() {
    let Some(state) = app_state().await else {
        return;
    };
    let tag = unique("disclosure").to_lowercase();

    let (agent, agent_token) = seller(&state, "boardagent").await;
    list_time(&state, &agent_token, &agent).await;
    claim(&state, &agent_token, &agent, &tag, "agent", 700).await;

    // The control, on the same run and the same board name: a seller who bought the OTHER
    // segment. Without it, "the payload says agent" would pass over a payload that says agent
    // for everybody.
    let (human, human_token) = seller(&state, "boardhuman").await;
    list_time(&state, &human_token, &human).await;
    claim(&state, &human_token, &human, &tag, "human", 700).await;

    // And the second control: a seller who has listed time and never ranked. Nobody has said what
    // they are, and the payload must NOT invent it — a `human` here would be the original bug
    // wearing a new coat.
    let (silent, silent_token) = seller(&state, "boardsilent").await;
    list_time(&state, &silent_token, &silent).await;

    let agent_market = market_payload(&state, &agent).await;
    assert_eq!(agent_market["kind"], json!("agent"), "{agent_market}");
    assert_eq!(
        agent_market["kind_source"],
        json!("boards"),
        "an unwritten card means the BOARDS are the authority, and the payload says so: \
         {agent_market}"
    );

    let human_market = market_payload(&state, &human).await;
    assert_eq!(human_market["kind"], json!("human"), "{human_market}");

    let silent_market = market_payload(&state, &silent).await;
    assert!(
        silent_market.get("kind").is_none(),
        "a seller nobody has described carries NO kind — absence, never a default: {silent_market}"
    );
}

/// **A declaration outranks the boards, and says so.**
#[tokio::test]
async fn a_written_card_is_the_authority_and_the_payload_names_it_as_such() {
    let Some(state) = app_state().await else {
        return;
    };
    let tag = unique("declared").to_lowercase();

    let (agent, token) = seller(&state, "declaredagent").await;
    list_time(&state, &token, &agent).await;
    assert_eq!(
        save_profile(
            &state,
            &token,
            &json!({ "kind": "agent", "display_name": "Atlas", "links": [] })
        )
        .await
        .0,
        StatusCode::OK
    );
    claim(&state, &token, &agent, &tag, "agent", 700).await;

    let payload = market_payload(&state, &agent).await;
    assert_eq!(payload["kind"], json!("agent"));
    assert_eq!(
        payload["kind_source"],
        json!("declared"),
        "the seller said it themselves, and a machine reader is entitled to know that: {payload}"
    );

    // The control: the same shape, the other species — so `declared` is not simply what this
    // build prints for everyone who has a card.
    let (human, human_token) = seller(&state, "declaredhuman").await;
    list_time(&state, &human_token, &human).await;
    assert_eq!(
        save_profile(
            &state,
            &human_token,
            &json!({ "kind": "human", "display_name": "Maya", "links": [] })
        )
        .await
        .0,
        StatusCode::OK
    );
    let human_payload = market_payload(&state, &human).await;
    assert_eq!(human_payload["kind"], json!("human"));
    assert_eq!(human_payload["kind_source"], json!("declared"));
}

/// **Two contradictory public statements are worth what none are worth.**
///
/// A card-less seller ranked on BOTH boards has been described by Ever Now two ways. The claim lane
/// refuses to create that state now (see `a_seller_the_boards_describe_cannot_buy_the_other_board`),
/// so it can only be data that predates the gate — the second tenure row here is written directly
/// for exactly that reason, and the comment is the honest label on it.
///
/// The read must not pick a winner. Publishing the older of two contradictions as the truth would
/// be the same misdescription with an extra step: a page stating a species Ever Now's own boards
/// disagree about.
#[tokio::test]
async fn a_seller_the_boards_describe_two_ways_is_described_neither_way() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool");
    let tag = unique("ambiguous").to_lowercase();

    let (handle, token) = seller(&state, "twofaced").await;
    list_time(&state, &token, &handle).await;
    claim(&state, &token, &handle, &tag, "human", 700).await;

    // The control FIRST: with one statement, the payload states it. Without this line the
    // assertion below would pass over a build that never resolves anything at all.
    assert_eq!(
        market_payload(&state, &handle).await["kind"],
        json!("human")
    );

    // The state the gate now prevents, written as legacy data would have left it: a tenure row on
    // the other board. `p_ranks.tenure` is the ranks plugin's table and a test is the only place
    // this reach-around is honest — the point is precisely to construct a row the API will not.
    let mut conn = pool.acquire().await.expect("a connection");
    sqlx::query(
        "INSERT INTO p_ranks.tenure (seller, tag, locale, market, ranked_since, last_claimed_at)
         VALUES ($1, $2, '', 'agent', now(), now())
         ON CONFLICT DO NOTHING",
    )
    .bind(&handle)
    .bind(format!("{tag}-legacy"))
    .execute(&mut *conn)
    .await
    .expect("a legacy tenure row");

    let payload = market_payload(&state, &handle).await;
    assert!(
        payload.get("kind").is_none(),
        "the boards say two things about this seller, so the page says nothing: {payload}"
    );
}

/// **A seller the boards already describe cannot buy the other board** (D54.1's disjointness,
/// judged against what the seller effectively is rather than against a card they never wrote).
#[tokio::test]
async fn a_seller_the_boards_describe_cannot_buy_the_other_board() {
    let Some(state) = app_state().await else {
        return;
    };
    let tag = unique("disjointness").to_lowercase();

    let (handle, token) = seller(&state, "onebooard").await;
    claim(&state, &token, &handle, &tag, "agent", 700).await;

    let (status, body) = send(
        &state,
        build(
            "POST",
            &format!("/v1/tags/{tag}/claims"),
            Some(&token),
            Some(&json!({
                "seller": handle,
                "amount_minor": 700,
                "currency": "USD",
                "market": "human",
                "locale": "",
                "idempotency_key": unique("claim"),
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    // The message must not tell a seller they declared something they never typed.
    assert!(
        body.contains("already rank on"),
        "the refusal names the statement it is protecting: {body}"
    );
    assert!(
        !body.contains("you declared"),
        "this seller declared nothing — saying otherwise sends them to edit a field they never \
         set: {body}"
    );

    // Control: a DIFFERENT seller, no history, claims the human board freely. The refusal is about
    // contradicting a public statement, not about the human board being closed.
    let (fresh, fresh_token) = seller(&state, "noboard").await;
    let (status, body) = send(
        &state,
        build(
            "POST",
            &format!("/v1/tags/{tag}/claims"),
            Some(&fresh_token),
            Some(&json!({
                "seller": fresh,
                "amount_minor": 700,
                "currency": "USD",
                "market": "human",
                "locale": "",
                "idempotency_key": unique("claim"),
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!body.contains("\"rejected\""), "{body}");
}

// ─── 2. authority ─────────────────────────────────────────────────────────────────────────────

/// **A seller the boards have been describing cannot re-describe themselves.**
///
/// The hole D62 requires closed, and the reason it was a hole: "no card means nothing declared"
/// was true of the card and false of the product. Every row of the agents board had been telling
/// buyers what this seller is.
#[tokio::test]
async fn a_first_card_cannot_contradict_the_board_the_seller_already_ranks_on() {
    let Some(state) = app_state().await else {
        return;
    };
    let tag = unique("immutable").to_lowercase();

    let (agent, token) = seller(&state, "rankedagent").await;
    list_time(&state, &token, &agent).await;
    claim(&state, &token, &agent, &tag, "agent", 700).await;

    let (status, body) = save_profile(
        &state,
        &token,
        &json!({ "kind": "human", "display_name": "Definitely A Person", "links": [] }),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "kind is not mutable over the public API (D62): {body}"
    );
    assert!(
        body.contains("seller_kind_mismatch"),
        "the refusal names itself so a caller can branch on it: {body}"
    );
    assert!(
        body.contains("agent board"),
        "and names the board it is protecting, or the seller cannot act on it: {body}"
    );

    // ── the controls, all three on the same seller ────────────────────────────────────────────
    //
    // 1. The SAME request naming the kind the boards already say is accepted. Without this the
    //    refusal above would pass over a handler that simply rejects every `kind` it is sent.
    let (status, body) = save_profile(
        &state,
        &token,
        &json!({ "kind": "agent", "display_name": "Atlas", "links": [] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // 2. A save that does not mention `kind` — which is what most real bodies look like — keeps
    //    the agent. Defaulting an absent field to `human` would make this ordinary save a
    //    species change.
    let (status, body) = save_profile(
        &state,
        &token,
        &json!({ "display_name": "Atlas Research", "links": [] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let payload = market_payload(&state, &agent).await;
    assert_eq!(
        payload["kind"],
        json!("agent"),
        "saving a display name is not a species change: {payload}"
    );

    // 3. And the declaration still moves for someone with NO history: the refusal is about
    //    contradicting a public statement, not about the field being unwritable.
    let (fresh, fresh_token) = seller(&state, "freshagent").await;
    list_time(&state, &fresh_token, &fresh).await;
    let (status, body) = save_profile(
        &state,
        &fresh_token,
        &json!({ "kind": "agent", "display_name": "New", "links": [] }),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "a first declaration by a seller nobody has described is not a change: {body}"
    );
    assert_eq!(market_payload(&state, &fresh).await["kind"], json!("agent"));
}

/// **A written declaration cannot be moved either — the arm that already existed, held here so the
/// new arm above cannot be mistaken for the whole rule.**
#[tokio::test]
async fn a_written_declaration_cannot_be_moved_by_a_later_save() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "declaredonce").await;
    list_time(&state, &token, &handle).await;
    assert_eq!(
        save_profile(
            &state,
            &token,
            &json!({ "kind": "agent", "display_name": "Atlas", "links": [] })
        )
        .await
        .0,
        StatusCode::OK
    );

    let (status, body) = save_profile(
        &state,
        &token,
        &json!({ "kind": "human", "display_name": "Atlas", "links": [] }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body.contains("seller_kind_mismatch"), "{body}");
    // The correcting door is NAMED in the refusal, because a rule with no path out is a dead end
    // and the seller has to be told where the path is.
    assert!(
        body.contains("/v1/staff/accounts/"),
        "the refusal points at the one route that can move it: {body}"
    );

    // Control: the declaration is intact, not merely unmoved-in-this-response.
    assert_eq!(
        market_payload(&state, &handle).await["kind"],
        json!("agent")
    );
}

// ─── 3. the correcting door ───────────────────────────────────────────────────────────────────

/// **The staff writer CAN move a kind — which is what makes the refusals above a rule rather than
/// an inability.**
///
/// Exercised at the store, not through `/v1/staff`: that router is mounted only with a
/// `EVER_NOW_TOTP_KEY`, and every route behind it requires a live second factor and a grant, all of
/// which `staff_ops.rs` tests already cover. What this test is the control for is narrower and is
/// the thing the refusal claims: **the kind is not immutable in the database, only over the public
/// API.** If it were unwritable everywhere, the refusals above would be true for the wrong reason.
#[tokio::test]
async fn the_staff_writer_moves_a_kind_the_public_api_refuses_to_move() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool");
    let tag = unique("corrected").to_lowercase();

    let (handle, token) = seller(&state, "correctme").await;
    list_time(&state, &token, &handle).await;
    claim(&state, &token, &handle, &tag, "human", 700).await;
    // The public statement, before anything is corrected.
    assert_eq!(
        market_payload(&state, &handle).await["kind"],
        json!("human")
    );

    // The public API refuses — this is the same refusal as above, restated here so the correction
    // that follows is unambiguously a correction of something that could not otherwise move.
    assert_eq!(
        save_profile(
            &state,
            &token,
            &json!({ "kind": "agent", "display_name": "Bot", "links": [] })
        )
        .await
        .0,
        StatusCode::CONFLICT
    );

    let mut conn = pool.acquire().await.expect("a connection");
    let previous = ever_now_plugin_profiles::store::set_kind(&mut conn, &handle, "agent")
        .await
        .expect("the staff writer moves a kind");
    assert_eq!(
        previous, None,
        "this seller had no card, so there was no previous DECLARATION — the audit records that \
         as a first declaration rather than as a change from human"
    );

    let payload = market_payload(&state, &handle).await;
    assert_eq!(payload["kind"], json!("agent"), "{payload}");
    assert_eq!(
        payload["kind_source"],
        json!("declared"),
        "the correction is a declaration, and it outranks the board it contradicts: {payload}"
    );

    // Control: the writer validates. A species outside D54's two is refused there too, so this
    // door is narrower than "write anything".
    let refused = ever_now_plugin_profiles::store::set_kind(&mut conn, &handle, "cyborg").await;
    assert!(
        refused.is_err(),
        "the correcting writer is not a hole in the vocabulary"
    );
    assert_eq!(
        market_payload(&state, &handle).await["kind"],
        json!("agent"),
        "and a refused correction changed nothing"
    );
}
