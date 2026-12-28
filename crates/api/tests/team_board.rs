// SPDX-License-Identifier: Apache-2.0
//! **The third board: Teams (spec 032, D118 amending D54).**
//!
//! `market = 'team'` is a board like the other two: a declared team buys rank on it and on no
//! other, nothing else buys rank on it, a team's claim costs what any claim costs, and the board,
//! its earned section, its live events and its MCP read are the other two boards' own, with `team`
//! in the market's place.
//!
//! The acceptance rows A1–A5 and A7's server half on real Postgres, each beside the control that
//! proves it can fail (A6 and A7's cache key are the web's, phase B). Beside them: the checkout
//! lane holds the same board rule (FR-005), the earned section keeps a team's earnings in the
//! Teams pool (FR-007), the global board ranks each segment on its own (FR-008), MCP reads the
//! Teams board (FR-005), and a team's claim is published and projected like any other (FR-011).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use ever_now_api::{AppState, plugins, router};
use ever_now_auth::{claim_handle, create_session, issue_login, verify_login};
use ever_now_checkout::backend::FakeBackend;
use ever_now_checkout::{CheckoutDeps, LEGAL_VERSIONS};
use ever_now_core::{Currency, Money};
use ever_now_db::{PgPool, apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_host::MoneyScope;
use ever_now_plugin_payments_fake::{
    FAKE_SIGNATURE_HEADER, FAKE_SIGNATURE_VALID, FakeRail, FakeSettlement,
};
use ever_now_plugin_ranks::{ClaimRequest, MANIFEST, RankPolicy, place_claim};
use ever_now_realtime::{Hub, PublicProjection};
use serde_json::{Value, json};
use sqlx::{Acquire as _, Row as _};
use time::{Duration, OffsetDateTime};
use tower::ServiceExt as _;

// ── harness ─────────────────────────────────────────────────────────────────────────────────────

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — a board and the money \
             on it are under test"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 6).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    for set in plugins::migration_sets() {
        apply_migrations(&pool, &set).await.expect("migrations");
    }
    Some(pool)
}

/// The launch posture (D77), with the screen passing so a held tag cannot be mistaken for one of
/// this file's own refusals.
async fn app_state() -> Option<AppState> {
    let mut state = AppState::new(Hub::new()).with_pool(pool().await?);
    state.require_auth = true;
    Some(state.with_screen(
        Some(Arc::new(ever_now_moderation_api::fake::FixedScreen::pass())),
        Some("test-policy".to_owned()),
    ))
}

/// [`app_state`] with a checkout rail behind it (the fake one), so `/v1/checkout/intents` is a
/// door that can actually open.
async fn checkout_state() -> Option<AppState> {
    railed_state().await.map(|(state, _)| state)
}

/// [`checkout_state`] with its rail in hand, so a test can complete a payment the way the buyer's
/// browser would and let the rail's notification book it.
async fn railed_state() -> Option<(AppState, Arc<FakeRail>)> {
    let scope = MoneyScope::from_parts(None, None).expect("scope");
    let rail = Arc::new(FakeRail::new());
    let state = app_state().await?.with_money_scope(scope.clone());
    Some((
        state.with_checkout(CheckoutDeps {
            backend: Arc::new(FakeBackend::new(Arc::clone(&rail))),
            scope,
            web_url: "http://web.test".to_owned(),
        }),
        rail,
    ))
}

/// A well-formed handle or slug (≤30 chars) no other run will draw.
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
    let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .expect("a response body");
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

async fn get(state: &AppState, uri: &str) -> (StatusCode, Value) {
    let (status, body) = send(state, build("GET", uri, None, None)).await;
    (status, serde_json::from_str(&body).unwrap_or(Value::Null))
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

/// Saves the card the dashboard writes, and insists it saved.
async fn save(state: &AppState, token: &str, body: &Value) {
    let (status, text) = send(
        state,
        build("PUT", "/v1/my/profile", Some(token), Some(body)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
}

/// A seller who has declared `kind`.
async fn declared(state: &AppState, label: &str, kind: &str) -> (String, String) {
    let (handle, token) = seller(state, label).await;
    save(
        state,
        &token,
        &json!({ "kind": kind, "display_name": "Declared", "links": [] }),
    )
    .await;
    (handle, token)
}

/// The board coordinates a claim names: whose rank, on which tag, in which market.
fn on<'a>(seller: &'a str, tag: &'a str, market: &'a str) -> (&'a str, &'a str, &'a str) {
    (seller, tag, market)
}

/// A rank claim through the direct lane, as the console sends one.
async fn claim_at(
    state: &AppState,
    token: &str,
    (seller, tag, market): (&str, &str, &str),
    amount_minor: i64,
    locale: &str,
) -> (StatusCode, String) {
    claim_keyed(
        state,
        token,
        on(seller, tag, market),
        amount_minor,
        locale,
        &unique("claim"),
    )
    .await
}

/// [`claim_at`] under a key the caller names — the key is how A4 finds the claim's money.
async fn claim_keyed(
    state: &AppState,
    token: &str,
    (seller, tag, market): (&str, &str, &str),
    amount_minor: i64,
    locale: &str,
    key: &str,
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
                "idempotency_key": key,
            })),
        ),
    )
    .await
}

/// A $5 claim on `tag`'s unscoped board, which must land.
async fn lands(state: &AppState, token: &str, seller: &str, tag: &str, market: &str) {
    let (status, body) = claim_at(state, token, on(seller, tag, market), 500, "").await;
    assert_eq!(status, StatusCode::OK, "{seller} on {market}: {body}");
    assert!(
        body.contains(r#""outcome":"claimed""#),
        "{seller} on {market}: the claim has to LAND, or nothing after it is about a ranked \
         seller: {body}"
    );
}

/// A refusal's words: the problem document's `detail`, or the body itself when it is not one.
fn detail(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|problem| problem["detail"].as_str().map(str::to_owned))
        .unwrap_or_else(|| body.to_owned())
}

/// How many tag names the screen was asked to queue for `tag`.
async fn tag_submissions(state: &AppState, tag: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM p_moderation.submission WHERE surface = 'tag.name' AND content = $1",
    )
    .bind(tag)
    .fetch_one(state.pool.as_ref().expect("a pool"))
    .await
    .expect("count")
}

/// `handle`'s row on `tag`'s board in `market`, or `None` when it is not there (or there is no
/// board at all — a tag board 404s when nobody has claimed it in that market today).
async fn tag_row(state: &AppState, tag: &str, market: &str, handle: &str) -> Option<Value> {
    let (status, board) = get(state, &format!("/v1/tags/{tag}/board?market={market}")).await;
    if status == StatusCode::NOT_FOUND {
        return None;
    }
    assert_eq!(status, StatusCode::OK, "{board}");
    assert_eq!(board["market"], market, "the board echoes its market");
    board["entries"]
        .as_array()?
        .iter()
        .find(|entry| entry["handle"] == handle)
        .cloned()
}

/// Every row of one global board, page by page — a shared board holds more than one page.
async fn every_row(state: &AppState, query: &str) -> Vec<Value> {
    let mut rows = Vec::new();
    for page in 1..=40 {
        let (status, board) = get(
            state,
            &format!("/v1/boards/today?{query}&per_page=100&page={page}"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{board}");
        let entries = board["entries"].as_array().cloned().unwrap_or_default();
        if entries.is_empty() {
            break;
        }
        rows.extend(entries);
    }
    rows
}

fn row_of<'a>(rows: &'a [Value], handle: &str) -> Option<&'a Value> {
    rows.iter().find(|row| row["seller"] == handle)
}

// ── A1, A7 (server): the Teams board takes a declared team, and is its own board ─────────────

/// **A1.** A declared team's claim on `team` lands on `(tag, team, today)` and is on that board's
/// read, wearing `team`. Control: the same team on `agent` and on `human` is `422` naming the
/// Teams board, before any tag is screened.
///
/// **A7, the server half.** `?market=team` is its own board — the team is not on the human board
/// of the same tag and the person on that board is not on the Teams board — and `team` is a value
/// the board routes take rather than one they fall back from: a market that is not a board is a
/// `400` on the tag board and on the global boards alike, never a quiet empty board.
#[tokio::test]
async fn a_team_ranks_on_the_teams_board_and_the_teams_board_is_its_own() {
    let Some(state) = app_state().await else {
        return;
    };
    let tag = unique("teams");
    let (team, team_token) = declared(&state, "crew", "team").await;
    let (person, person_token) = declared(&state, "maya", "human").await;

    for market in ["agent", "human"] {
        let fresh = unique("refused");
        let (status, body) =
            claim_at(&state, &team_token, on(&team, &fresh, market), 500, "").await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{market}: {body}");
        assert!(
            detail(&body).contains(r#""market": "team""#),
            "{market}: the refusal names the Teams board: {body}"
        );
        assert_eq!(tag_submissions(&state, &fresh).await, 0, "{market}");
    }

    lands(&state, &team_token, &team, &tag, "team").await;
    lands(&state, &person_token, &person, &tag, "human").await;

    let row = tag_row(&state, &tag, "team", &team)
        .await
        .expect("the team is on the Teams board");
    assert_eq!(row["kind"], "team", "{row}");
    assert_eq!(row["rank"], 1, "{row}");
    assert_eq!(row["amountMinor"], 500, "{row}");
    assert!(tag_row(&state, &tag, "team", &person).await.is_none());
    assert!(
        tag_row(&state, &tag, "human", &team).await.is_none(),
        "a team's claim is not on the human board of the same tag"
    );
    assert!(
        tag_row(&state, &tag, "human", &person).await.is_some(),
        "the control: the human board of that tag exists and holds its person"
    );

    for uri in [
        format!("/v1/tags/{tag}/board?market=robot"),
        "/v1/boards/today?market=robot".to_owned(),
        "/v1/boards/all?market=robot".to_owned(),
        "/v1/boards/preview?market=robot".to_owned(),
        "/v1/tags?market=robot".to_owned(),
    ] {
        let (status, body) = send(&state, build("GET", &uri, None, None)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}: {body}");
        let (status, body) = send(
            &state,
            build("GET", &uri.replace("robot", "team"), None, None),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::OK,
            "the control, {uri} with team: {body}"
        );
    }
}

// ── A2, A3: nothing else ranks on Teams ─────────────────────────────────────────────────────

/// **A2.** A declared agent's claim on `team` is `422` naming the Agents board, and so is a
/// declared person's naming theirs. Control: the agent's claim on `agent` lands.
#[tokio::test]
async fn an_agent_or_a_person_is_refused_on_the_teams_board() {
    let Some(state) = app_state().await else {
        return;
    };
    for (kind, label) in [("agent", "bot"), ("human", "solo")] {
        let (handle, token) = declared(&state, label, kind).await;
        let tag = unique("noteam");
        let (status, body) = claim_at(&state, &token, on(&handle, &tag, "team"), 500, "").await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{kind}: {body}");
        assert!(
            detail(&body).contains(&format!(r#""market": "{kind}""#)),
            "{kind}: the refusal names the board to use: {body}"
        );
        assert_eq!(tag_submissions(&state, &tag).await, 0, "{kind}");
        assert!(tag_row(&state, &tag, "team", &handle).await.is_none());
        lands(&state, &token, &handle, &tag, kind).await;
    }
}

/// **A3 (OP-032-1).** A seller who has declared nothing is `422` on `team` — a team board lists
/// declared teams — while their `human` claim behaves exactly as before. And once that claim has
/// described them, `team` is refused for the ordinary reason: they rank as a person.
#[tokio::test]
async fn a_seller_who_declared_nothing_cannot_claim_the_teams_board() {
    let Some(state) = app_state().await else {
        return;
    };
    let (bare, token) = seller(&state, "bare").await;
    let tag = unique("bare");
    let (status, body) = claim_at(&state, &token, on(&bare, &tag, "team"), 500, "").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(
        body.contains("declare your team first: a team board lists teams"),
        "{body}"
    );
    assert_eq!(tag_submissions(&state, &tag).await, 0);

    // The control: today's behaviour on the human board, unchanged.
    lands(&state, &token, &bare, &tag, "human").await;

    let (status, body) =
        claim_at(&state, &token, on(&bare, &unique("bare"), "team"), 500, "").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.contains("already rank on"), "{body}");
}

// ── A4: a team's rank costs what anybody's rank costs ───────────────────────────────────────

/// One claim's ledger postings, in a shape two claims can be compared in: the entry kind, the
/// account (the payer's own payable spelled `payable:{payer}`, since two payers are two
/// accounts), and the amount.
async fn postings(state: &AppState, key: &str) -> Vec<(String, String, i64)> {
    let rows = sqlx::query(
        "SELECT e.kind, a.key, p.amount_minor
           FROM ledger_posting p
           JOIN ledger_account a ON a.id = p.account_id
           JOIN ledger_entry   e ON e.id = p.entry_id
          WHERE e.reference LIKE $1
          ORDER BY e.id, a.key, p.amount_minor",
    )
    .bind(format!("ranks:claim:{key}:%"))
    .fetch_all(state.pool.as_ref().expect("a pool"))
    .await
    .expect("postings");
    rows.iter()
        .map(|row| {
            let account: String = row.try_get("key").expect("key");
            let account = if account.starts_with("payable:") {
                "payable:{payer}".to_owned()
            } else {
                account
            };
            (
                row.try_get("kind").expect("kind"),
                account,
                row.try_get("amount_minor").expect("amount"),
            )
        })
        .collect()
}

/// Whether any of `shape`'s postings lands on a fee account.
fn has_fee(shape: &[(String, String, i64)]) -> bool {
    shape
        .iter()
        .any(|(_, account, _)| account.starts_with("fees:"))
}

/// One seller's day on a fresh board: a $5 entry, a $1 climb, a $5 climb. Returns the three
/// answers and the money of the two that landed.
async fn a_day_of_claims(
    state: &AppState,
    token: &str,
    seller: &str,
    market: &str,
) -> (Vec<Value>, Vec<Vec<(String, String, i64)>>) {
    let tag = unique("price");
    let mut answers = Vec::new();
    let mut money = Vec::new();
    for amount in [500, 100, 500] {
        let key = unique("k");
        let (status, body) =
            claim_keyed(state, token, on(seller, &tag, market), amount, "", &key).await;
        assert_eq!(status, StatusCode::OK, "{market} {amount}: {body}");
        let answer: Value = serde_json::from_str(&body).expect("json");
        if answer["outcome"] == "claimed" {
            money.push(postings(state, &key).await);
        }
        answers.push(answer);
    }
    (answers, money)
}

/// **A4 (D55, D90, D115).** A team's $5 claim and an agent's $5 claim are charged $5.00 each with
/// no fee, and post the same entries to the same accounts; a $1 climb is refused on both in the
/// same words, because the climb minimum is $5 (D90 as amended — the spec's "$1 climb" predates
/// it); a $5 climb is charged $5.00 on both, and posts alike.
///
/// The control: a fixture that adds one fee posting to the agent's money makes the comparison
/// fail, so "identical" above is a comparison that can say no.
#[tokio::test]
async fn a_team_claim_is_charged_exactly_what_an_agent_claim_is() {
    let Some(state) = app_state().await else {
        return;
    };
    let (team, team_token) = declared(&state, "payteam", "team").await;
    let (agent, agent_token) = declared(&state, "payagent", "agent").await;
    let (team_answers, team_money) = a_day_of_claims(&state, &team_token, &team, "team").await;
    let (agent_answers, agent_money) = a_day_of_claims(&state, &agent_token, &agent, "agent").await;

    for (step, (team_answer, agent_answer)) in team_answers.iter().zip(&agent_answers).enumerate() {
        assert_eq!(
            team_answer["outcome"], agent_answer["outcome"],
            "step {step}"
        );
        assert_eq!(team_answer["reason"], agent_answer["reason"], "step {step}");
        assert_eq!(team_answer["charged_minor"], agent_answer["charged_minor"]);
        assert_eq!(
            team_answer["buyer_fee_minor"],
            agent_answer["buyer_fee_minor"]
        );
    }
    assert_eq!(team_answers[0]["charged_minor"], 500, "{}", team_answers[0]);
    assert_eq!(team_answers[0]["buyer_fee_minor"], 0, "{}", team_answers[0]);
    assert_eq!(
        team_answers[1]["outcome"], "rejected",
        "{}",
        team_answers[1]
    );
    assert!(
        team_answers[1]["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("minimum top-up")),
        "{}",
        team_answers[1]
    );
    assert_eq!(team_answers[2]["charged_minor"], 500, "{}", team_answers[2]);
    assert_eq!(team_answers[2]["total_today_minor"], 1_000);

    assert_eq!(
        team_money.len(),
        2,
        "the entry and the $5 climb moved money"
    );
    assert_eq!(
        team_money, agent_money,
        "a team's rank posts exactly an agent's"
    );
    for shape in &team_money {
        assert!(!shape.is_empty(), "the claim's money was posted");
        assert!(!has_fee(shape), "D115: no fee posting: {shape:?}");
        // Credits are negative in this ledger's postings (a debit is +, a credit is -).
        let to_ranks: i64 = shape
            .iter()
            .filter(|(_, account, _)| account == "revenue:ever_now:ranks")
            .map(|(_, _, minor)| minor)
            .sum();
        assert_eq!(
            to_ranks, -500,
            "the whole $5 is credited to rank revenue: {shape:?}"
        );
    }

    // The control: one fee posting, and the same comparison fails.
    let mut with_fee = agent_money[0].clone();
    with_fee.push((
        "money.settled_platform".to_owned(),
        "fees:ever_now:buyer".to_owned(),
        25,
    ));
    assert!(has_fee(&with_fee));
    assert_ne!(team_money[0], with_fee, "the comparison can fail");
}

// ── A5, FR-012: a team's hours and earnings are the team's ──────────────────────────────────

/// A listing, which a slot must belong to and which the board reads time sold through.
async fn listing(state: &AppState, seller: &str) {
    sqlx::query(
        "INSERT INTO p_auction.listing (seller, block_nanos, floor_minor, currency)
         VALUES ($1, 3600000000000, 5000, 'USD')
         ON CONFLICT (seller) DO NOTHING",
    )
    .bind(seller)
    .execute(state.pool.as_ref().expect("a pool"))
    .await
    .expect("a listing");
}

/// A block of `seconds` sold by `seller` and settled now, as `record_sale` writes one.
async fn sold(state: &AppState, seller: &str, seconds: i64) {
    let start = OffsetDateTime::now_utc() + Duration::days(1);
    sqlx::query(
        "INSERT INTO p_auction.slot
             (id, seller, buyer, amount_minor, currency, start_at, end_at, status,
              release_state, settled_at)
         VALUES ($1, $2, $3, 9000, 'USD', $4, $5, 'scheduled', 'none', now())",
    )
    .bind(ulid::Ulid::new().to_string())
    .bind(seller)
    .bind(unique("buyer"))
    .bind(start)
    .bind(start + Duration::seconds(seconds))
    .execute(state.pool.as_ref().expect("a pool"))
    .await
    .expect("a settled slot");
}

/// A settled sale's credit to `seller`, posted as `map_settle` posts one.
async fn settled(state: &AppState, seller: &str, net_minor: i64) {
    use ever_now_ledger::{NewEntry, Posting, ensure_account, post};
    let pool = state.pool.as_ref().expect("a pool");
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let seller_key = format!("seller:{seller}");
    let payable = format!("payable:{}", unique("buyer"));
    let usd = |minor: i64| Money::from_minor(minor, Currency::Usd);
    ensure_account(&mut tx, &payable, "liability", "USD")
        .await
        .expect("payable");
    ensure_account(&mut tx, &seller_key, "liability", "USD")
        .await
        .expect("seller");
    for fee in ["fees:ever_now:buyer", "fees:ever_now:seller"] {
        ensure_account(&mut tx, fee, "revenue", "USD")
            .await
            .expect("fee account");
    }
    let entry = NewEntry::new(
        "money.settled",
        MoneyScope::from_parts(None, None)
            .expect("scope")
            .platform_entity,
        vec![
            Posting::debit(&payable, usd(net_minor + 1_000)),
            Posting::credit(&seller_key, usd(net_minor)).expect("credit"),
            Posting::credit("fees:ever_now:buyer", usd(400)).expect("credit"),
            Posting::credit("fees:ever_now:seller", usd(600)).expect("credit"),
        ],
    )
    .with_reference(format!("auction:{}:settle", unique("cap")));
    post(&mut tx, &entry).await.expect("post the settlement");
    tx.commit().await.expect("commit");
}

/// One figure off `handle`'s row on `tag`'s `market` board.
async fn figure(state: &AppState, tag: &str, market: &str, handle: &str, key: &str) -> i64 {
    tag_row(state, tag, market, handle)
        .await
        .unwrap_or_else(|| panic!("{handle} is on the {market} board of {tag}"))[key]
        .as_i64()
        .unwrap_or_else(|| panic!("{handle}'s row carries {key}"))
}

/// **A5 + FR-012.** A team whose member `maya` is also a seller in her own right sells two hours
/// and earns: the team's row on the Teams board shows both, and `maya`'s row on the Humans board
/// does not move. Control: `maya`'s own two hours and earnings do move her row — so the absence
/// above is about whose sale it was, not about her row being unable to change.
#[tokio::test]
async fn a_teams_sale_counts_for_the_team_and_never_on_a_members_row() {
    let Some(state) = app_state().await else {
        return;
    };
    let tag = unique("hours");
    let (maya, maya_token) = declared(&state, "maya", "human").await;
    let (team, team_token) = seller(&state, "crew").await;
    save(
        &state,
        &team_token,
        &json!({
            "kind": "team",
            "display_name": "Crew",
            "members": [
                { "display_name": "Maya", "kind": "human", "handle": maya, "is_lead": true },
                { "display_name": "Triage", "kind": "agent", "operated": false },
            ],
        }),
    )
    .await;
    lands(&state, &team_token, &team, &tag, "team").await;
    lands(&state, &maya_token, &maya, &tag, "human").await;
    listing(&state, &team).await;
    listing(&state, &maya).await;
    let read = |market: &'static str, who: String, key: &'static str| {
        let (state, tag) = (state.clone(), tag.clone());
        async move { figure(&state, &tag, market, &who, key).await }
    };

    let (maya_hours, maya_earned) = (
        read("human", maya.clone(), "secondsSold").await,
        read("human", maya.clone(), "earnedMinor").await,
    );
    let (team_hours, team_earned) = (
        read("team", team.clone(), "secondsSold").await,
        read("team", team.clone(), "earnedMinor").await,
    );

    sold(&state, &team, 7_200).await;
    settled(&state, &team, 9_000).await;
    assert_eq!(
        read("team", team.clone(), "secondsSold").await,
        team_hours + 7_200
    );
    assert_eq!(
        read("team", team.clone(), "earnedMinor").await,
        team_earned + 9_000
    );
    assert_eq!(
        read("human", maya.clone(), "secondsSold").await,
        maya_hours,
        "the team's two hours are not its member's hours"
    );
    assert_eq!(
        read("human", maya.clone(), "earnedMinor").await,
        maya_earned,
        "the team's earnings are not its member's earnings"
    );

    // The control: her own sale is hers.
    sold(&state, &maya, 7_200).await;
    settled(&state, &maya, 4_000).await;
    assert_eq!(
        read("human", maya.clone(), "secondsSold").await,
        maya_hours + 7_200
    );
    assert_eq!(
        read("human", maya.clone(), "earnedMinor").await,
        maya_earned + 4_000
    );
    assert_eq!(
        read("team", team.clone(), "secondsSold").await,
        team_hours + 7_200,
        "and a member's own sale is not the team's"
    );
}

/// **FR-007.** A team with counted earnings today and no claim is in the Teams board's earned
/// section, and in neither other board's; a person's earnings are in the Humans one. The pool is
/// read through a fresh state's cache, after the credits, so nothing cached before them answers.
#[tokio::test]
async fn a_teams_earnings_are_in_the_teams_earned_section_only() {
    let Some(state) = app_state().await else {
        return;
    };
    let (team, _) = declared(&state, "earnteam", "team").await;
    let (person, _) = declared(&state, "earnone", "human").await;
    settled(&state, &team, 1_234_500).await;
    settled(&state, &person, 1_234_500).await;
    state.earned_pools.invalidate();

    let teams = every_row(&state, "market=team").await;
    let row = row_of(&teams, &team).expect("the team is in the Teams earned section");
    assert_eq!(row["basis"], "earned", "{row}");
    assert_eq!(row["kind"], "team", "{row}");
    assert!(
        row_of(&teams, &person).is_none(),
        "a person is not in the Teams pool"
    );

    let humans = every_row(&state, "market=human").await;
    assert!(
        row_of(&humans, &team).is_none(),
        "a team is not in the Humans pool"
    );
    assert!(
        row_of(&humans, &person).is_some(),
        "the control: a person's earnings are in the Humans pool"
    );
    let agents = every_row(&state, "market=agent").await;
    assert!(
        row_of(&agents, &team).is_none(),
        "a team is not in the Agents pool"
    );
}

/// **FR-008.** The global board's per-row tags line ranks each seller on the tag board of their
/// own segment: two teams on one tag hold #1 and #2 of its Teams board although a person paid
/// more on the same tag, and that person is #1 of its Humans board. Each board is read on a locale
/// nobody else claims on, so the rows are this test's alone; the tag ranks are the unscoped
/// boards', as every row's are.
#[tokio::test]
async fn the_global_boards_rank_each_segment_on_its_own() {
    let Some(state) = app_state().await else {
        return;
    };
    let tag = unique("segment");
    let locale = unique("zz");
    let (first, first_token) = declared(&state, "crewa", "team").await;
    let (second, second_token) = declared(&state, "crewb", "team").await;
    let (person, person_token) = declared(&state, "rich", "human").await;
    for (who, token, market, minor) in [
        (&first, &first_token, "team", 900),
        (&second, &second_token, "team", 700),
        (&person, &person_token, "human", 2_000),
    ] {
        for scope in ["", locale.as_str()] {
            let (status, body) = claim_at(&state, token, on(who, &tag, market), minor, scope).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            assert!(body.contains(r#""outcome":"claimed""#), "{body}");
        }
    }

    let teams = every_row(&state, &format!("market=team&locale={locale}")).await;
    let sellers: Vec<&str> = teams
        .iter()
        .filter_map(|row| row["seller"].as_str())
        .collect();
    assert_eq!(sellers, vec![first.as_str(), second.as_str()]);
    for (who, rank) in [(&first, 1), (&second, 2)] {
        let row = row_of(&teams, who).expect("a team row");
        assert_eq!(row["kind"], "team", "{row}");
        assert_eq!(
            row["tags"],
            json!([{ "tag": tag, "rank": rank }]),
            "the Teams board of {tag} ranks {who} #{rank}, whatever the Humans board holds"
        );
    }
    let humans = every_row(&state, &format!("market=human&locale={locale}")).await;
    let row = row_of(&humans, &person).expect("the control: the person's row");
    assert_eq!(row["tags"], json!([{ "tag": tag, "rank": 1 }]));
    assert!(row_of(&humans, &first).is_none() && row_of(&humans, &second).is_none());
}

// ── FR-005: the checkout lane holds the same rule; MCP reads the Teams board ────────────────

/// A claim checkout for `tag`, signed in as `token` or signed out for `handle`.
async fn claim_intent(
    state: &AppState,
    token: Option<&str>,
    handle: Option<&str>,
    market: &str,
) -> (StatusCode, String) {
    let mut body = json!({
        "kind": "claim",
        "tag": unique("co"),
        "market": market,
        "amount_minor": 500,
        "currency": "USD",
        "idempotency_key": unique("cok"),
        "accept": {
            "tos": LEGAL_VERSIONS.tos,
            "privacy": LEGAL_VERSIONS.privacy,
            "disclosures": LEGAL_VERSIONS.disclosures,
        },
    });
    if let Some(handle) = handle {
        body["handle"] = json!(handle);
        body["email"] = json!(format!("{}@example.test", unique("co")));
    }
    send(
        state,
        build("POST", "/v1/checkout/intents", token, Some(&body)),
    )
    .await
}

/// **FR-005.** The checkout — the only door onto the boards on a deployment with a real rail —
/// applies the claim lane's board rule: a declared team prepares a claim on `team` and is `422` on
/// `agent`; a declared agent is `422` on `human` and prepares on `agent`; a signed-out claim for a
/// new handle is `422` on `team` and prepares on `human`. Every refusal has its prepared control
/// beside it.
#[tokio::test]
async fn the_checkout_lane_holds_the_same_board_rule() {
    let Some(state) = checkout_state().await else {
        return;
    };
    let (_, team_token) = declared(&state, "coteam", "team").await;
    let (_, agent_token) = declared(&state, "coagent", "agent").await;
    let fresh = unique("cobare");
    let cases = [
        (
            Some(team_token.as_str()),
            None,
            "team",
            "agent",
            r#""market": "team""#,
        ),
        (
            Some(agent_token.as_str()),
            None,
            "agent",
            "human",
            r#""market": "agent""#,
        ),
        (
            None,
            Some(fresh.as_str()),
            "human",
            "team",
            "declare your team first",
        ),
    ];
    for (token, handle, allowed, refused, words) in cases {
        let (status, body) = claim_intent(&state, token, handle, refused).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{refused}: {body}"
        );
        assert!(detail(&body).contains(words), "{refused}: {body}");
        let (status, body) = claim_intent(&state, token, handle, allowed).await;
        assert_eq!(
            status,
            StatusCode::CREATED,
            "the control, {allowed}: {body}"
        );
        assert!(body.contains(r#""charged_minor":500"#), "{body}");
        assert!(
            body.contains(r#""fee_minor":0"#),
            "D115 on the card lane too: {body}"
        );
    }
}

/// One JSON-RPC call through the real router.
async fn rpc(state: &AppState, method: &str, params: &Value) -> Value {
    let (status, body) = send(
        state,
        build(
            "POST",
            "/mcp",
            None,
            Some(&json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_str(&body).expect("json")
}

/// **FR-005, MCP.** `get_tag_ranking` with `market: "team"` reads the Teams board — the same
/// board its REST route serves — and both board tools list `team` in their `market` enum. The
/// control: a market that is not a board is refused as an invalid argument, not read as `human`.
#[tokio::test]
async fn mcp_reads_the_teams_board() {
    let Some(state) = app_state().await else {
        return;
    };
    let tag = unique("mcpteam");
    let (team, team_token) = declared(&state, "mcpcrew", "team").await;
    lands(&state, &team_token, &team, &tag, "team").await;

    let reply = rpc(
        &state,
        "tools/call",
        &json!({ "name": "get_tag_ranking", "arguments": { "tag": tag, "market": "team" } }),
    )
    .await;
    let data = &reply["result"]["structuredContent"]["data"];
    assert_eq!(data["market"], "team", "{reply}");
    assert_eq!(data["entries"][0]["handle"], team, "{reply}");
    let (_, rest) = get(&state, &format!("/v1/tags/{tag}/board?market=team")).await;
    assert_eq!(
        data["entries"], rest["entries"],
        "the tool and its route agree"
    );

    let refused = rpc(
        &state,
        "tools/call",
        &json!({ "name": "get_tag_ranking", "arguments": { "tag": tag, "market": "robot" } }),
    )
    .await;
    assert!(refused.get("result").is_none(), "{refused}");
    // An invalid argument, refused in words that list the boards the tool takes: `team` is among
    // them, so the control is one a revert of the Teams board fails, not only one a fallback to
    // `human` would.
    assert_eq!(refused["error"]["code"], -32602, "{refused}");
    let words = refused["error"]["message"].as_str().unwrap_or_default();
    assert!(
        words.contains("`robot`") && words.contains("`team`"),
        "{refused}"
    );

    let tools = rpc(&state, "tools/list", &json!({})).await;
    for name in ["get_tag_ranking", "search_tags"] {
        let tool = tools["result"]["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .find(|tool| tool["name"] == name)
            .expect("the tool is listed");
        assert_eq!(
            tool["inputSchema"]["properties"]["market"]["enum"],
            json!(["human", "agent", "team"]),
            "{name}"
        );
    }
}

// ── FR-011: published and projected like any other claim ────────────────────────────────────

/// Places a claim through the plugin, applies it, and returns the events it published.
async fn published(
    state: &AppState,
    seller: &str,
    tag: &str,
    market: &str,
) -> Vec<(String, Value)> {
    let pool = state.pool.as_ref().expect("a pool");
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let claimed = place_claim(
        &mut tx,
        &ClaimRequest {
            seller: seller.to_owned(),
            payer: ulid::Ulid::new().to_string(),
            tag: tag.to_owned(),
            locale: String::new(),
            market: market.to_owned(),
            amount: Money::from_minor(500, Currency::Usd),
            idempotency_key: unique("ev"),
            rail_ref: None,
        },
        OffsetDateTime::now_utc(),
        &RankPolicy::defaults(),
    )
    .await
    .expect("place_claim");
    ever_now_plugin_host::apply(
        &mut tx,
        MANIFEST.id,
        MANIFEST.capabilities,
        &MoneyScope::launch_defaults(),
        &claimed.effects,
    )
    .await
    .expect("apply");
    tx.commit().await.expect("commit");
    claimed
        .effects
        .as_slice()
        .iter()
        .filter_map(|effect| match effect {
            ever_now_plugin_api::Effect::Event(event) => {
                Some((event.topic.clone(), event.data.clone()))
            }
            _ => None,
        })
        .collect()
}

/// This file's own far-future window of the activity feed, disjoint from `activity_feed.rs`'s
/// (2098, 2099) and below them, so neither file's fixtures can push the other's out of `limit=50`.
const FEED_WINDOW: (&str, &str) = ("2097-05-01", "2097-06-01");

/// Moves this test's two claims to the top of the shared feed, into [`FEED_WINDOW`], after
/// clearing what a previous run left there.
///
/// The feed takes no filter, and the shared database's other claims are stamped "now" by every
/// test running beside this one — so a claim stamped "now" here is in the newest fifty only while
/// fewer than fifty others land after it, which is a property of the run, not of the code under
/// test. A window no product row can occupy makes the lookup by handle below deterministic.
async fn to_the_top_of_the_feed(state: &AppState, claims: &[(&str, &str)]) {
    let pool = state.pool.as_ref().expect("a pool");
    sqlx::query(
        "DELETE FROM p_ranks.claim
          WHERE updated_at >= $1::timestamptz AND updated_at < $2::timestamptz",
    )
    .bind(FEED_WINDOW.0)
    .bind(FEED_WINDOW.1)
    .execute(pool)
    .await
    .expect("clear the window");
    for (seller, tag) in claims {
        sqlx::query(
            "UPDATE p_ranks.claim SET updated_at = $3::timestamptz + interval '1 day'
              WHERE seller = $1 AND tag = $2",
        )
        .bind(seller)
        .bind(tag)
        .bind(FEED_WINDOW.0)
        .execute(pool)
        .await
        .expect("stamp the claim");
    }
}

/// **FR-011.** A team's claim publishes on `boards/{locale}/team` and on its tag board's `team`
/// topic, and `rank.claimed` projects onto the public stream with exactly the fields a person's
/// claim projects. Then the activity feed carries it as a team's claim (`market: "team"`), keyed
/// exactly like the person's item beside it — the control that the feed is not dropping or adding
/// a field for teams.
#[tokio::test]
async fn a_teams_claim_is_published_and_fed_like_any_other() {
    let Some(state) = app_state().await else {
        return;
    };
    let tag = unique("live");
    let (team, _) = declared(&state, "livecrew", "team").await;
    let (person, _) = declared(&state, "liveone", "human").await;
    let team_events = published(&state, &team, &tag, "team").await;
    let person_events = published(&state, &person, &tag, "human").await;
    let topics: Vec<&str> = team_events
        .iter()
        .map(|(topic, _)| topic.as_str())
        .collect();
    assert!(
        topics.contains(&format!("board/{tag}//team").as_str()),
        "{topics:?}"
    );
    assert!(topics.contains(&"boards//team"), "{topics:?}");

    let projection = PublicProjection::ever_now_defaults();
    let keys = |data: &Value| {
        let projected = projection.project(ever_now_plugin_ranks::RANK_CLAIMED, data);
        let mut keys: Vec<String> = projected
            .as_object()
            .expect("an object")
            .keys()
            .cloned()
            .collect();
        keys.sort();
        keys
    };
    let (_, team_data) = team_events
        .iter()
        .find(|(topic, _)| topic == "boards//team")
        .expect("the global topic");
    let (_, person_data) = person_events
        .iter()
        .find(|(topic, _)| topic == "boards//human")
        .expect("the person's global topic");
    assert_eq!(keys(team_data), keys(person_data));
    assert_eq!(team_data["market"], "team");

    to_the_top_of_the_feed(&state, &[(&team, &tag), (&person, &tag)]).await;
    let (status, feed) = get(&state, "/v1/activity?limit=50").await;
    assert_eq!(status, StatusCode::OK, "{feed}");
    let item = |who: &str| {
        feed["events"]
            .as_array()
            .expect("events")
            .iter()
            .find(|event| {
                event["seller"] == who && event["tag"] == tag && event["kind"] == "rank.claimed"
            })
            .cloned()
            .unwrap_or_else(|| panic!("{who}'s claim is in the feed: {feed}"))
    };
    let (team_item, person_item) = (item(&team), item(&person));
    assert_eq!(team_item["market"], "team", "{team_item}");
    assert_eq!(person_item["market"], "human", "{person_item}");
    let names = |value: &Value| {
        let mut names: Vec<String> = value
            .as_object()
            .expect("an item")
            .keys()
            .cloned()
            .collect();
        names.sort();
        names
    };
    assert_eq!(names(&team_item), names(&person_item));
}

// ── FR-004, FR-005 at the booking: the rule is judged where the claim is placed ─────────────

/// A signed-in claim checkout for `$5` on `tag`'s board in `market`, which must prepare. Returns
/// the checkout's id and the payment the rail prepared for it.
async fn sheet(state: &AppState, token: &str, tag: &str, market: &str) -> (String, String) {
    let body = json!({
        "kind": "claim",
        "tag": tag,
        "market": market,
        "amount_minor": 500,
        "currency": "USD",
        "idempotency_key": unique("sheet"),
        "accept": { "tos": LEGAL_VERSIONS.tos, "privacy": LEGAL_VERSIONS.privacy },
    });
    let (status, text) = send(
        state,
        build("POST", "/v1/checkout/intents", Some(token), Some(&body)),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{market}: {text}");
    let id = serde_json::from_str::<Value>(&text).expect("json")["checkout_id"]
        .as_str()
        .expect("a checkout id")
        .to_owned();
    let payment = checkout_row(state, &id)
        .await
        .rail_ref
        .expect("a prepared payment");
    (id, payment)
}

async fn checkout_row(state: &AppState, id: &str) -> ever_now_checkout::store::CheckoutRow {
    let mut conn = state
        .pool
        .as_ref()
        .expect("a pool")
        .acquire()
        .await
        .expect("connection");
    ever_now_checkout::store::by_id(&mut conn, id)
        .await
        .expect("read")
        .expect("the checkout exists")
}

/// The rail's notification that `payment` was captured, signed the fake rail's way, through the
/// real webhook route — the booking under test. Returns the booking's outcome token.
async fn deliver(state: &AppState, payment: &str) -> String {
    let notification = Request::builder()
        .method("POST")
        .uri("/v1/webhooks/stripe")
        .header(FAKE_SIGNATURE_HEADER, FAKE_SIGNATURE_VALID)
        .header("content-type", "application/json")
        .body(Body::from(
            json!({ "id": unique("evt"), "type": "capture_succeeded", "object": payment })
                .to_string(),
        ))
        .expect("a well-formed request");
    let (status, text) = send(state, notification).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "a signed delivery is answered: {text}"
    );
    serde_json::from_str::<Value>(&text).expect("json")["outcome"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// The buyer pays at the rail (a claim is the capture lane), and the notification books it.
async fn pay(state: &AppState, rail: &FakeRail, payment: &str) -> String {
    rail.settle_intent(payment, FakeSettlement::Captured)
        .expect("the payment exists");
    deliver(state, payment).await
}

/// Every market `seller` holds a claim on, read from the table the booking writes.
async fn claimed_markets(state: &AppState, seller: &str) -> Vec<String> {
    sqlx::query_scalar("SELECT market FROM p_ranks.claim WHERE seller = $1 ORDER BY market")
        .bind(seller)
        .fetch_all(state.pool.as_ref().expect("a pool"))
        .await
        .expect("claims")
}

/// The state a refused booking left its checkout in, and the refusal it recorded.
async fn refused(state: &AppState, id: &str) -> (String, String) {
    let row = checkout_row(state, id).await;
    (row.state, row.refusal_reason.unwrap_or_default())
}

/// A card-less seller opens a `human` sheet, declares `team` before paying (allowed: no
/// card, no board yet), then pays. The booking judges the seller as they are when the money
/// lands, so it is refused naming the Teams board and the capture is refunded — no claim row, and
/// no human board row for a declared team.
///
/// The control: the same flow without the declaration books, and the claim is on the human
/// board, so the refusal above is the kind's and not a booking that refuses every claim.
#[tokio::test]
async fn a_kind_declared_after_the_sheet_opened_is_judged_at_the_booking() {
    let Some((state, rail)) = railed_state().await else {
        return;
    };
    let (late, token) = seller(&state, "late").await;
    let (id, payment) = sheet(&state, &token, &unique("late"), "human").await;
    save(
        &state,
        &token,
        &json!({ "kind": "team", "display_name": "Late Crew", "links": [] }),
    )
    .await;
    let outcome = pay(&state, &rail, &payment).await;
    assert!(outcome.starts_with("refused:refunding:"), "{outcome}");
    let (row_state, reason) = refused(&state, &id).await;
    assert_eq!(row_state, "refunding", "the capture is being returned");
    assert!(reason.contains(r#""market": "team""#), "{reason}");
    assert!(claimed_markets(&state, &late).await.is_empty());

    let (steady, token) = seller(&state, "steady").await;
    let (id, payment) = sheet(&state, &token, &unique("steady"), "human").await;
    let outcome = pay(&state, &rail, &payment).await;
    assert!(
        outcome.starts_with("booked:board:"),
        "the control: {outcome}"
    );
    assert_eq!(checkout_row(&state, &id).await.state, "booked");
    assert_eq!(claimed_markets(&state, &steady).await, vec!["human"]);
}

/// **A seller's kind, the two-sheet variant.** A card-less seller opens a `human` sheet and an `agent` sheet
/// before either is paid — both prepare, because nobody has described them yet. The first payment
/// books and makes them a human on every row of that board; the second is then a claim on the
/// other species' board, refused and refunded. One seller, one board.
#[tokio::test]
async fn two_sheets_for_two_boards_book_the_first_and_refund_the_second() {
    let Some((state, rail)) = railed_state().await else {
        return;
    };
    let (both, token) = seller(&state, "both").await;
    let (_, human) = sheet(&state, &token, &unique("both"), "human").await;
    let (agent_id, agent) = sheet(&state, &token, &unique("both"), "agent").await;

    let first = pay(&state, &rail, &human).await;
    assert!(first.starts_with("booked:board:"), "{first}");
    let second = pay(&state, &rail, &agent).await;
    assert!(second.starts_with("refused:refunding:"), "{second}");
    let (row_state, reason) = refused(&state, &agent_id).await;
    assert_eq!(row_state, "refunding");
    assert!(reason.contains("already rank on"), "{reason}");
    assert_eq!(claimed_markets(&state, &both).await, vec!["human"]);
}

/// **FR-004, OP-032-1.** A card-less seller whose only team statement is tenure — the shape
/// the seeded corpus mints — is refused on `team` by the claim lane and by the checkout, and told
/// to declare; on `human` and `agent` it is told the same, never sent to `team` to be refused there. The controls: a declared team lands on `team`, and so does this seller once it has
/// declared, so the refusal is the missing declaration's.
#[tokio::test]
async fn a_team_only_the_boards_describe_declares_before_it_buys_the_teams_board() {
    let Some(state) = checkout_state().await else {
        return;
    };
    let (crew, token) = seller(&state, "crewonly").await;
    published(&state, &crew, &unique("seeded"), "team").await;

    let tag = unique("crewonly");
    let (status, body) = claim_at(&state, &token, on(&crew, &tag, "team"), 500, "").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(
        detail(&body).starts_with("declare your team first: a team board lists teams"),
        "{body}"
    );
    assert_eq!(tag_submissions(&state, &tag).await, 0);
    let (status, body) = claim_intent(&state, Some(&token), None, "team").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(detail(&body).contains("declare your team first"), "{body}");
    // And on the other boards the same sentence, not "rank on the team board": sent to `team`
    // there and told to declare here, it would bounce between two refusals.
    for market in ["human", "agent"] {
        let (status, body) = claim_at(&state, &token, on(&crew, &tag, market), 500, "").await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{market}: {body}");
        assert!(
            detail(&body).starts_with("declare your team first"),
            "{market}: {body}"
        );
        let (status, body) = claim_intent(&state, Some(&token), None, market).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{market}: {body}");
        assert!(
            detail(&body).contains("declare your team first"),
            "{market}: {body}"
        );
    }

    let (declared_team, declared_token) = declared(&state, "crewdeclared", "team").await;
    lands(&state, &declared_token, &declared_team, &tag, "team").await;
    save(
        &state,
        &token,
        &json!({ "kind": "team", "display_name": "Crew", "links": [] }),
    )
    .await;
    lands(&state, &token, &crew, &tag, "team").await;
}

/// **FR-005, end to end.** A declared team buys the Teams board through the checkout: the sheet
/// prepares at $5.00 with no fee, the rail captures, the notification books, and the claim is on
/// the Teams board of that tag and on no other.
#[tokio::test]
async fn a_declared_team_buys_the_teams_board_through_the_checkout() {
    let Some((state, rail)) = railed_state().await else {
        return;
    };
    let (team, token) = declared(&state, "paycrew", "team").await;
    let tag = unique("paycrew");
    let (id, payment) = sheet(&state, &token, &tag, "team").await;
    let row = checkout_row(&state, &id).await;
    assert_eq!(row.charged.minor(), 500);
    assert_eq!(row.fee.minor(), 0, "D115");

    let outcome = pay(&state, &rail, &payment).await;
    assert!(
        outcome.starts_with(&format!("booked:board:{tag}//team/")),
        "{outcome}"
    );
    let on_teams = tag_row(&state, &tag, "team", &team)
        .await
        .expect("the team is on the Teams board");
    assert_eq!(on_teams["amountMinor"], 500, "{on_teams}");
    assert_eq!(on_teams["kind"], "team", "{on_teams}");
    assert!(tag_row(&state, &tag, "human", &team).await.is_none());
    assert_eq!(claimed_markets(&state, &team).await, vec!["team"]);
}

// ── the seller's kind lock: a decision and a change of kind are one after the other ─────────

/// Whether some transaction is queued on `handle`'s kind lock right now. An advisory lock on a
/// `bigint` key is listed with its high half in `classid`, its low half in `objid` and
/// `objsubid = 1`.
async fn queued_on_kind_lock(state: &AppState, handle: &str) -> bool {
    let waiting: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_locks
          WHERE locktype = 'advisory' AND NOT granted AND objsubid = 1
            AND classid::bigint = (hashtextextended($1, 0) >> 32) & 4294967295
            AND objid::bigint = hashtextextended($1, 0) & 4294967295",
    )
    .bind(ever_now_checkout::seller_kind::hold_key(handle))
    .fetch_one(state.pool.as_ref().expect("a pool"))
    .await
    .expect("pg_locks");
    waiting > 0
}

/// Waits up to ten seconds for `request` to queue on `handle`'s kind lock, and fails the test
/// unless it did: finished early, or never seen waiting, the request did not interleave with the
/// change the caller holds open, and whatever it answers afterwards proves nothing about the race.
/// Asserted again at the end, so the caller commits while the request is provably still waiting.
async fn assert_queued<T>(state: &AppState, handle: &str, request: &tokio::task::JoinHandle<T>) {
    for _ in 0..100 {
        assert!(
            !request.is_finished(),
            "the request finished while the change was still uncommitted: it did not wait on \
             `{handle}`'s kind lock"
        );
        if queued_on_kind_lock(state, handle).await {
            assert!(
                !request.is_finished(),
                "still waiting when the change commits"
            );
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("the request never queued on `{handle}`'s kind lock");
}

/// **A change of kind, the race.** A booking that lands while a change of kind is in flight waits for it and is
/// judged by it. The change is the card's own writer (staff's `set_kind`) under the lock the
/// writers take, holding `team` uncommitted while a `human` payment's notification arrives.
/// Without the lock the booking would read the card as it was — no card — and book a human row
/// that the commit a moment later turns into a declared team's.
///
/// The control is the first test's: the same booking with no change of kind books.
#[tokio::test]
async fn a_booking_waits_for_a_change_of_kind_in_flight_and_is_judged_by_it() {
    let Some((state, rail)) = railed_state().await else {
        return;
    };
    let (racing, token) = seller(&state, "racebook").await;
    let (id, payment) = sheet(&state, &token, &unique("racebook"), "human").await;
    rail.settle_intent(&payment, FakeSettlement::Captured)
        .expect("the payment exists");

    let pool = state.pool.as_ref().expect("a pool");
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    ever_now_checkout::seller_kind::hold(&mut tx, &racing)
        .await
        .expect("the lock");
    ever_now_plugin_profiles::store::set_kind(&mut tx, &racing, "team")
        .await
        .expect("the change of kind");
    let booking = {
        let (state, payment) = (state.clone(), payment.clone());
        tokio::spawn(async move { deliver(&state, &payment).await })
    };
    assert_queued(&state, &racing, &booking).await;
    tx.commit().await.expect("commit");

    let outcome = booking.await.expect("the delivery");
    assert!(outcome.starts_with("refused:refunding:"), "{outcome}");
    let (_, reason) = refused(&state, &id).await;
    assert!(reason.contains(r#""market": "team""#), "{reason}");
    assert!(claimed_markets(&state, &racing).await.is_empty());
}

/// **The direct lane, the same race.** The claim lane judges the board before the screen, which
/// can be a model call, and places the claim in a later transaction — so it judges again there,
/// under the lock. A change of kind in flight across that gap is waited for and judged by: the
/// `human` claim is `422` naming the Teams board, and no row lands. Without the second judgement
/// the claim would land on the strength of the first one, read before the change committed.
///
/// The control: the same claim with nothing in flight lands (A3's `human` control).
#[tokio::test]
async fn a_direct_claim_waits_for_a_change_of_kind_in_flight_and_is_judged_by_it() {
    let Some(state) = app_state().await else {
        return;
    };
    let (racing, token) = seller(&state, "raceclaim").await;
    let pool = state.pool.as_ref().expect("a pool");
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    ever_now_checkout::seller_kind::hold(&mut tx, &racing)
        .await
        .expect("the lock");
    ever_now_plugin_profiles::store::set_kind(&mut tx, &racing, "team")
        .await
        .expect("the change of kind");
    let claiming = {
        let (state, token, racing) = (state.clone(), token.clone(), racing.clone());
        tokio::spawn(async move {
            claim_at(
                &state,
                &token,
                on(&racing, &unique("raceclaim"), "human"),
                500,
                "",
            )
            .await
        })
    };
    assert_queued(&state, &racing, &claiming).await;
    tx.commit().await.expect("commit");

    let (status, body) = claiming.await.expect("the claim");
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(detail(&body).contains(r#""market": "team""#), "{body}");
    assert!(claimed_markets(&state, &racing).await.is_empty());
}

/// **A change of kind, the other side of the race.** A profile save that lands while a claim is in flight waits
/// for it and is judged by it: the claim (here its tenure row, written under the lock the booking
/// takes) makes this card-less seller a human, so the save's `team` is refused in the first
/// judgement's own `409`, and no card is written. Without the save's second judgement under the
/// lock it would have read "no history" before the claim committed and declared a team over a
/// human board row.
///
/// The control: the first test's save, with no claim in flight, declares `team` with a `200`.
#[tokio::test]
async fn a_save_waits_for_a_claim_in_flight_and_is_judged_by_it() {
    let Some(state) = app_state().await else {
        return;
    };
    let (racing, token) = seller(&state, "racesave").await;
    let pool = state.pool.as_ref().expect("a pool");
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    ever_now_checkout::seller_kind::hold(&mut tx, &racing)
        .await
        .expect("the lock");
    sqlx::query(
        "INSERT INTO p_ranks.tenure (seller, tag, locale, market, ranked_since, last_claimed_at)
         VALUES ($1, $2, '', 'human', now(), now())",
    )
    .bind(&racing)
    .bind(unique("racesave"))
    .execute(&mut *tx)
    .await
    .expect("the claim's tenure");
    let saving = {
        let (state, token) = (state.clone(), token.clone());
        tokio::spawn(async move {
            let body = json!({ "kind": "team", "display_name": "Racing", "links": [] });
            send(
                &state,
                build("PUT", "/v1/my/profile", Some(&token), Some(&body)),
            )
            .await
        })
    };
    assert_queued(&state, &racing, &saving).await;
    tx.commit().await.expect("commit");

    let (status, body) = saving.await.expect("the save");
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body.contains("seller_kind_mismatch"), "{body}");
    let mut conn = pool.acquire().await.expect("connection");
    let now_known = ever_now_checkout::seller_kind::effective(&mut conn, &racing)
        .await
        .expect("read")
        .expect("the boards describe them");
    assert_eq!(now_known.kind, "human");
    assert_eq!(
        now_known.source,
        ever_now_checkout::seller_kind::Source::Boards,
        "no card was written"
    );
}

/// **A save that never named a kind, whose kind moved under it.** A card-less seller saves a bio
/// (no `kind` in the body, so it resolves to whatever is true when it is read — nothing, then) while
/// an `agent` claim is in flight. Under the lock the save sees the claim's board, and is told its
/// kind changed while it saved and to reload: not `seller_kind_mismatch`, which would lecture it
/// about a declaration it never sent ("describing you as a agent"). Nothing is written.
///
/// The control: the same bio-only save with nothing in flight saves, and keeps the boards' kind.
#[tokio::test]
async fn a_bio_only_save_whose_kind_moved_under_it_is_told_to_reload() {
    let Some(state) = app_state().await else {
        return;
    };
    let (racing, token) = seller(&state, "racebio").await;
    let bio_only = json!({ "display_name": "Bio Only", "bio": "Just the bio.", "links": [] });
    let pool = state.pool.as_ref().expect("a pool");
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    ever_now_checkout::seller_kind::hold(&mut tx, &racing)
        .await
        .expect("the lock");
    sqlx::query(
        "INSERT INTO p_ranks.tenure (seller, tag, locale, market, ranked_since, last_claimed_at)
         VALUES ($1, $2, '', 'agent', now(), now())",
    )
    .bind(&racing)
    .bind(unique("racebio"))
    .execute(&mut *tx)
    .await
    .expect("the claim's tenure");
    let saving = {
        let (state, token, body) = (state.clone(), token.clone(), bio_only.clone());
        tokio::spawn(async move {
            send(
                &state,
                build("PUT", "/v1/my/profile", Some(&token), Some(&body)),
            )
            .await
        })
    };
    assert_queued(&state, &racing, &saving).await;
    tx.commit().await.expect("commit");

    let (status, body) = saving.await.expect("the save");
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body.contains("seller_kind_changed"), "{body}");
    assert!(body.contains("reload"), "{body}");
    assert!(!body.contains("seller_kind_mismatch"), "{body}");
    let mut conn = pool.acquire().await.expect("connection");
    let known = ever_now_checkout::seller_kind::effective(&mut conn, &racing)
        .await
        .expect("read")
        .expect("the boards describe them");
    assert_eq!(
        known.source,
        ever_now_checkout::seller_kind::Source::Boards,
        "no card was written"
    );

    let (status, body) = send(
        &state,
        build("PUT", "/v1/my/profile", Some(&token), Some(&bio_only)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "the control: {body}");
    let saved: Value = serde_json::from_str(&body).expect("json");
    assert_eq!(
        saved["kind"], "agent",
        "the save keeps the boards' kind: {saved}"
    );
}
