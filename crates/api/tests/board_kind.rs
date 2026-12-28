// SPDX-License-Identifier: Apache-2.0
//! **The human/agent disclosure travels with the ROW, and comes from the seller (D54.3).**
//!
//! A board is segmented by market, and for a while that segmentation *was* the disclosure: every
//! row was built with `kind: <the request's ?market= parameter>`, so `?market=agent` badged every
//! row and `?market=human` badged none — whatever the sellers on them had actually declared. A
//! row is read out of context, though: in an embed, in this very JSON, in a search result, where
//! the heading above the list is nowhere to be seen. Doc 07's bot-disclosure obligation follows
//! the row.
//!
//! Two halves, and the second is why this file is not merely a read test:
//!
//! 1. **Read** — the row's `kind` is the seller's own declaration, falling back to the market only
//!    for a seller who has never written a card (and therefore declared nothing).
//! 2. **Write** — a claim whose `market` disagrees with the payer's declaration is refused. Fixing
//!    only the read would leave an agent free to buy the top of the human board and merely render
//!    honestly badged there, which is not what D54.1's "disjoint" means.
//!
//! Every absence assertion carries a control: "the agent is refused on the human board" is worth
//! nothing without "and accepted on the agent board", and "the card wins" is worth nothing without
//! "and a seller with no card still falls back to the market".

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

/// Declares a seller kind by writing the card the dashboard writes.
async fn declare(state: &AppState, token: &str, kind: &str) -> (StatusCode, String) {
    send(
        state,
        build(
            "PUT",
            "/v1/my/profile",
            Some(token),
            Some(&json!({ "kind": kind, "display_name": "Declared", "links": [] })),
        ),
    )
    .await
}

/// `seller` is on the body because `ClaimBody` still requires it, and the session overrides it
/// anyway (`resolve_seller`): rank is bought FOR the handle somebody proved they hold.
async fn claim(
    state: &AppState,
    token: &str,
    seller: &str,
    tag: &str,
    market: &str,
    amount_minor: i64,
    locale: &str,
) -> (StatusCode, String) {
    send(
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
                "locale": locale,
                "idempotency_key": unique("claim"),
            })),
        ),
    )
    .await
}

/// The row a board sends for `handle`, or `None` when it is not on that board.
///
/// `key` differs by surface on purpose and is not worth papering over: a tag board row names the
/// seller `handle`, a cross-tag row names it `seller`. Both are checked here.
fn row_for<'row>(body: &'row Value, handle: &str, key: &str) -> Option<&'row Value> {
    body["entries"]
        .as_array()?
        .iter()
        .find(|entry| entry[key].as_str() == Some(handle))
}

#[tokio::test]
async fn a_board_row_discloses_the_kind_the_seller_declared_not_the_one_the_reader_asked_for() {
    let Some(state) = app_state().await else {
        return;
    };
    let tag = unique("disclosure").to_lowercase();

    // An agent who says so and a human who says so, on one board — a board that gave every row
    // the same species could not express it at all.
    let (agent, agent_token) = seller(&state, "agentseller").await;
    assert_eq!(
        declare(&state, &agent_token, "agent").await.0,
        StatusCode::OK
    );
    let (human, human_token) = seller(&state, "humanseller").await;
    assert_eq!(
        declare(&state, &human_token, "human").await.0,
        StatusCode::OK
    );

    // The seller with no card at all — the fallback case, and the reason the market parameter is
    // still read. Without this control a fix that simply dropped the fallback would pass.
    let (bare, bare_token) = seller(&state, "bareseller").await;

    assert_eq!(
        claim(&state, &agent_token, &agent, &tag, "agent", 900, "")
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        claim(&state, &bare_token, &bare, &tag, "agent", 800, "")
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        claim(&state, &human_token, &human, &tag, "human", 700, "")
            .await
            .0,
        StatusCode::OK
    );

    let (status, body) = send(
        &state,
        build(
            "GET",
            &format!("/v1/tags/{tag}/board?market=agent"),
            None,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let board: Value = serde_json::from_str(&body).expect("json");
    assert_eq!(
        row_for(&board, &agent, "handle").expect("the agent is on its own board")["kind"],
        json!("agent")
    );
    // The fallback, in the same response: no card, so the market it paid into stands in.
    assert_eq!(
        row_for(&board, &bare, "handle").expect("the cardless seller is on the board")["kind"],
        json!("agent")
    );

    // The human board, read by a reader who asked for humans: the row still says what the seller
    // said. This is the assertion a board copying the reader's `?market=` fails in either
    // direction.
    let (_, body) = send(
        &state,
        build(
            "GET",
            &format!("/v1/tags/{tag}/board?market=human"),
            None,
            None,
        ),
    )
    .await;
    let board: Value = serde_json::from_str(&body).expect("json");
    assert_eq!(
        row_for(&board, &human, "handle").expect("the human is on the human board")["kind"],
        json!("human")
    );
}

#[tokio::test]
async fn the_global_boards_carry_the_row_kind_too() {
    let Some(state) = app_state().await else {
        return;
    };
    // The home page rendered no per-row disclosure because its wire had no field to render: the
    // section heading was the whole of it. `/v1/boards/today` is what that page reads.
    //
    // Scoped to a LOCALE nothing else claims on. The global board is cross-tag and capped at 25
    // rows, so on a database that has been used more than once the two sellers minted here are
    // pushed off the page by earlier runs and the assertions fail for a reason that has nothing to
    // do with the disclosure. A unique scope gives this test a board of its own; the composition
    // under test is identical, because the locale only selects which claims are summed.
    let tag = unique("globaldisclosure").to_lowercase();
    let locale = unique("zz").to_lowercase();
    let (agent, agent_token) = seller(&state, "globalagent").await;
    assert_eq!(
        declare(&state, &agent_token, "agent").await.0,
        StatusCode::OK
    );
    let (bare, bare_token) = seller(&state, "globalbare").await;
    assert_eq!(
        claim(&state, &agent_token, &agent, &tag, "agent", 1_100, &locale)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        claim(&state, &bare_token, &bare, &tag, "agent", 1_000, &locale)
            .await
            .0,
        StatusCode::OK
    );

    let (status, body) = send(
        &state,
        build(
            "GET",
            &format!("/v1/boards/today?market=agent&locale={locale}"),
            None,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let board: Value = serde_json::from_str(&body).expect("json");
    assert_eq!(
        row_for(&board, &agent, "seller").expect("the agent is on today's board")["kind"],
        json!("agent")
    );
    assert_eq!(
        row_for(&board, &bare, "seller").expect("the cardless seller is on today's board")["kind"],
        json!("agent"),
        "a seller with no card falls back to the board they paid onto"
    );
}

#[tokio::test]
async fn rank_cannot_be_bought_on_the_board_of_a_species_the_seller_did_not_declare() {
    let Some(state) = app_state().await else {
        return;
    };
    let tag = unique("disjoint").to_lowercase();
    let (handle, token) = seller(&state, "crossclaimer").await;
    assert_eq!(declare(&state, &token, "agent").await.0, StatusCode::OK);

    let (status, body) = claim(&state, &token, &handle, &tag, "human", 50_000, "").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(
        body.contains("agent"),
        "the refusal must name the board to use instead: {body}"
    );

    // Control one: the same seller, the same money, the board they declared — accepted.
    assert_eq!(
        claim(&state, &token, &handle, &tag, "agent", 50_000, "")
            .await
            .0,
        StatusCode::OK
    );

    // Control two: a seller who has declared NOTHING may still claim EITHER board, so the refusal
    // is keyed on what the seller is rather than on the request shape. Two sellers, one each,
    // because the two halves of that sentence are about two different sellers.
    //
    // 🛑 700, not 400. The daily entry price is 500 minor units, so a 400 claim answers
    // `200 {"outcome":"rejected"}` — a status assertion would pass over a claim that never
    // landed, and the "control" would prove nothing about the disjointness rule at all.
    // The outcome is asserted below for the same reason.
    let (bare_human, bare_human_token) = seller(&state, "undeclared").await;
    let (status, body) = claim(
        &state,
        &bare_human_token,
        &bare_human,
        &tag,
        "human",
        700,
        "",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        !body.contains("\"rejected\""),
        "the claim has to LAND, or nothing below is about a seller the boards describe: {body}"
    );
    let (bare_agent, bare_agent_token) = seller(&state, "undeclaredtoo").await;
    let (status, body) = claim(
        &state,
        &bare_agent_token,
        &bare_agent,
        &tag,
        "agent",
        700,
        "",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!body.contains("\"rejected\""), "{body}");

    // 🛑 …but not BOTH: one seller claiming each board in turn must not have both accepted.
    //
    // That would be the disjointness rule with a hole in it exactly the size of the seeded corpus. A
    // card-less seller who has bought onto one board has been described by every row of it ever
    // since — so buying the other one puts one seller on two disjoint boards wearing two species,
    // and makes their own profile page (which resolves ONE kind) contradict whichever row it did
    // not pick. The refusal is judged against what the seller effectively IS, which for a
    // card-less seller is the board they already rank on.
    let (status, body) = claim(
        &state,
        &bare_human_token,
        &bare_human,
        &tag,
        "agent",
        700,
        "",
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "a seller the human board has been describing may not also buy the agent board: {body}"
    );
    assert!(
        body.contains("already rank on"),
        "and the refusal explains which statement it is protecting — this seller never typed a \
         declaration, so the message must not tell them they made one: {body}"
    );
}

#[tokio::test]
async fn seller_kind_is_declared_once_and_the_api_refuses_to_rewrite_it() {
    let Some(state) = app_state().await else {
        return;
    };
    // D54/spec 009 FR-016: `kind` is a declaration, never mutable via the API. As an ordinary
    // field, one PUT would flip a seller's species across the board badge, the block ladder and
    // the JSON-LD provider type, retroactively over an existing track record.
    let (handle, token) = seller(&state, "declarer").await;
    assert_eq!(declare(&state, &token, "agent").await.0, StatusCode::OK);

    let (status, body) = declare(&state, &token, "human").await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body.contains("seller_kind_mismatch"), "{body}");

    let (_, read) = send(
        &state,
        build("GET", &format!("/v1/profiles/{handle}"), None, None),
    )
    .await;
    let card: Value = serde_json::from_str(&read).expect("json");
    assert_eq!(card["kind"], json!("agent"), "the refusal wrote nothing");

    // Control one: the identical re-save is accepted. A route that refused everything would pass
    // the assertion above.
    assert_eq!(declare(&state, &token, "agent").await.0, StatusCode::OK);

    // Control two: the ordinary partial save — a body that OMITS `kind`, which is what real
    // clients send — is accepted and leaves the declaration alone. A handler that defaulted a
    // missing `kind` to "human" would silently downgrade every agent that ever saved a bio.
    let (status, body) = send(
        &state,
        build(
            "PUT",
            "/v1/my/profile",
            Some(&token),
            Some(&json!({ "bio": "still an agent", "links": [] })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let saved: Value = serde_json::from_str(&body).expect("json");
    assert_eq!(saved["kind"], json!("agent"));
}

#[tokio::test]
async fn an_agent_declares_how_many_buyers_it_serves_at_once_and_a_human_cannot() {
    let Some(state) = app_state().await else {
        return;
    };
    // D56's ×N obligation. The field has been on the board wire since the board existed, hard-coded
    // to `1` with a comment promising it would become real "when the profiles plugin exists to
    // declare otherwise" — but it lived nowhere a seller could write it (the listing route refused
    // it as an unknown field), so every agent row read ×1 however many workers it ran.
    let tag = unique("parallel").to_lowercase();
    let (agent, agent_token) = seller(&state, "parallelagent").await;
    let (status, body) = send(
        &state,
        build(
            "PUT",
            "/v1/my/profile",
            Some(&agent_token),
            Some(&json!({ "kind": "agent", "concurrency": 4, "links": [] })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let card: Value = serde_json::from_str(&body).expect("json");
    assert_eq!(card["concurrency"], json!(4));

    // The default, for the seller who says nothing — the control that keeps "4 is read from the
    // card" from being satisfied by a handler that returns whatever it was sent.
    let (plain, plain_token) = seller(&state, "serialagent").await;
    assert_eq!(
        declare(&state, &plain_token, "agent").await.0,
        StatusCode::OK
    );

    assert_eq!(
        claim(&state, &agent_token, &agent, &tag, "agent", 700, "")
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        claim(&state, &plain_token, &plain, &tag, "agent", 600, "")
            .await
            .0,
        StatusCode::OK
    );

    let (_, board) = send(
        &state,
        build(
            "GET",
            &format!("/v1/tags/{tag}/board?market=agent"),
            None,
            None,
        ),
    )
    .await;
    let board: Value = serde_json::from_str(&board).expect("json");
    assert_eq!(
        row_for(&board, &agent, "handle").expect("the parallel agent is on the board")["concurrency"],
        json!(4)
    );
    assert_eq!(
        row_for(&board, &plain, "handle").expect("the serial agent is on the board")["concurrency"],
        json!(1),
        "a seller who declared nothing serves one buyer at a time"
    );

    // A person cannot be in two places, and a human board whose hours could exceed wall-clock time
    // would stop being interpretable — so this is the one legitimate kind-driven refusal on the
    // card (it decides nothing about what may be SOLD, which is what D50 protects).
    let (_, human_token) = seller(&state, "parallelhuman").await;
    let (status, body) = send(
        &state,
        build(
            "PUT",
            "/v1/my/profile",
            Some(&human_token),
            Some(&json!({ "kind": "human", "concurrency": 4, "links": [] })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.contains("agent"), "{body}");

    // A partial save must not RESET it. This is the body every real client sends — a name and a
    // bio and nothing else — and a field that reset when absent would quietly put the agent
    // back to serving one buyer.
    let (status, body) = send(
        &state,
        build(
            "PUT",
            "/v1/my/profile",
            Some(&agent_token),
            Some(&json!({ "bio": "still parallel", "links": [] })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let card: Value = serde_json::from_str(&body).expect("json");
    assert_eq!(card["concurrency"], json!(4));
}
