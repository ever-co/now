// SPDX-License-Identifier: Apache-2.0
//! **The Operated ("Ops") and Automated badges, "operated by", and the agent track record (spec
//! 031, D117).**
//!
//! The acceptance rows A1 and A5–A7 on real Postgres, each beside the control that proves it can
//! fail, and the user stories around them: US1 (an operated agent and its provider), US2 (an
//! automated agent), US3 (the owner's switch-offs), US4 (the track record and its caps) and US6 (a
//! team). A3 and A4 live with the access record they extend, in `agent_access.rs`; A2 and A8 are
//! the web's.
//!
//! The screen is a fake that holds any text carrying [`HOLD`] and records which surface each call
//! was for, so one field can be held while the rest of the same save publishes, and "not screened
//! again" is a count rather than an assumption.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering},
};

use async_trait::async_trait;
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use ever_now_api::{AppState, plugins, router};
use ever_now_auth::{claim_handle, create_session, issue_login, verify_login};
use ever_now_core::{Currency, Money};
use ever_now_db::{PgPool, apply as apply_migrations, connect};
use ever_now_moderation_api::{Category, ModerationScreen, ScreenRequest, Verdict};
use ever_now_plugin_host::{MoneyScope, apply};
use ever_now_plugin_profiles::operated;
use ever_now_plugin_ranks::{ClaimRequest, MANIFEST, RankPolicy, place_claim};
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use sqlx::Acquire as _;
use time::OffsetDateTime;
use tower::ServiceExt as _;

/// The marker the fake screen holds on.
const HOLD: &str = "HOLDME";

/// Holds any submission carrying [`HOLD`] and passes the rest, remembering which surface each call
/// screened — and, when armed, lets another writer commit WHILE a save is out screening its bio,
/// which is the one window a save cannot see into.
#[derive(Debug, Default)]
struct HoldsMarked {
    surfaces: Mutex<Vec<&'static str>>,
    meanwhile: Mutex<Option<Meanwhile>>,
}

/// What another writer commits while a save screens its bio. Runs once, then disarms.
#[derive(Debug)]
enum Meanwhile {
    /// A reviewer approves this held track record — the staff desk's own write.
    Approve {
        pool: PgPool,
        handle: String,
        content: String,
    },
    /// An Ever Ops workspace credential sets the link and the mark through the same store write the
    /// workspace route's save ends in.
    Link { pool: PgPool, handle: String },
}

impl Meanwhile {
    async fn run(self) {
        match self {
            Self::Approve {
                pool,
                handle,
                content,
            } => {
                let mut conn = pool.acquire().await.expect("a connection");
                assert!(
                    operated::publish_track_record(
                        &mut conn,
                        &handle,
                        &content,
                        OffsetDateTime::now_utc()
                    )
                    .await
                    .expect("the approval")
                );
            }
            Self::Link { pool, handle } => {
                let mut conn = pool.acquire().await.expect("a connection");
                operated::apply(
                    &mut conn,
                    &handle,
                    operated::Submitted {
                        ever_ops_link: Some(Some(operated::EverOpsLink {
                            instance_url: "https://ops-app.ever.co".to_owned(),
                            kind: "agent".to_owned(),
                            reference: "agent-mid-save".to_owned(),
                            provider_ref: "provider-mid-save".to_owned(),
                        })),
                        managed_by: Some(Some(operated::EVER_OPS.to_owned())),
                        automated: Some(Some(false)),
                        ..operated::Submitted::default()
                    },
                )
                .await
                .expect("the workspace write");
            }
        }
    }
}

impl HoldsMarked {
    fn calls_on(&self, surface: &str) -> usize {
        self.surfaces
            .lock()
            .expect("the call log")
            .iter()
            .filter(|seen| **seen == surface)
            .count()
    }
}

#[async_trait]
impl ModerationScreen for HoldsMarked {
    async fn screen(&self, request: &ScreenRequest) -> Verdict {
        self.surfaces
            .lock()
            .expect("the call log")
            .push(request.surface.as_str());
        let meanwhile = if request.surface == ever_now_moderation_api::Surface::ProfileBio {
            self.meanwhile.lock().expect("the hook").take()
        } else {
            None
        };
        if let Some(meanwhile) = meanwhile {
            meanwhile.run().await;
        }
        if request.content.contains(HOLD) {
            Verdict::Fail {
                categories: vec![Category::FraudOrSpam],
            }
        } else {
            Verdict::Pass
        }
    }
}

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — a public disclosure \
             is under test"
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

/// The state, and the screen behind it so a test can read its log.
async fn counted_state() -> Option<(AppState, std::sync::Arc<HoldsMarked>)> {
    let mut state = AppState::new(Hub::new()).with_pool(pool().await?);
    state.require_auth = true;
    let screen = std::sync::Arc::new(HoldsMarked::default());
    let state = state.with_screen(Some(screen.clone()), Some("test-policy".to_owned()));
    Some((state, screen))
}

async fn app_state() -> Option<AppState> {
    Some(counted_state().await?.0)
}

/// A well-formed handle (≤30 chars) no other test run will draw.
fn unique(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() % 1_000_000_000)
        .unwrap_or_default();
    format!("{label}-{nanos}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

fn build(
    method: &str,
    path: &str,
    auth: Option<(&str, &str)>,
    body: Option<&Value>,
) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some((header, value)) = auth {
        builder = builder.header(header, value);
    }
    match body {
        Some(body) => builder
            .header("content-type", "application/json")
            .body(Body::from(body.to_string())),
        None => builder.body(Body::empty()),
    }
    .expect("a well-formed request")
}

async fn send_raw(state: &AppState, request: Request<Body>) -> (StatusCode, Vec<u8>) {
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("the router cannot fail");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .expect("a response body");
    (status, bytes.to_vec())
}

async fn send(state: &AppState, request: Request<Body>) -> (StatusCode, String) {
    let (status, bytes) = send_raw(state, request).await;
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

async fn save(state: &AppState, token: &str, body: &Value) -> (StatusCode, String) {
    send(
        state,
        build(
            "PUT",
            "/v1/my/profile",
            Some(("x-ever-now-session", token)),
            Some(body),
        ),
    )
    .await
}

async fn saved(state: &AppState, token: &str, body: &Value) -> Value {
    let (status, text) = save(state, token, body).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    serde_json::from_str(&text).expect("json")
}

async fn get_json(state: &AppState, path: &str, token: Option<&str>) -> Value {
    let auth = token.map(|token| ("x-ever-now-session", token));
    let (status, body) = send(state, build("GET", path, auth, None)).await;
    assert_eq!(status, StatusCode::OK, "{path}: {body}");
    serde_json::from_str(&body).expect("json")
}

async fn public(state: &AppState, handle: &str) -> Value {
    get_json(state, &format!("/v1/profiles/{handle}"), None).await
}

async fn row_card(state: &AppState, handle: &str) -> Value {
    get_json(state, &format!("/v1/boards/cards/{handle}"), None).await
}

/// The owner's dashboard card.
async fn mine(state: &AppState, token: &str) -> Value {
    get_json(state, "/v1/my/overview", Some(token)).await["profile"].clone()
}

/// MCP `get_profile`, unwrapped to the card it carries.
async fn mcp_profile(state: &AppState, handle: &str) -> Value {
    let (status, body) = send(
        state,
        build(
            "POST",
            "/mcp",
            None,
            Some(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": "get_profile", "arguments": { "handle": handle } },
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let reply: Value = serde_json::from_str(&body).expect("json");
    reply["result"]["structuredContent"]["data"].clone()
}

/// The OG card's bytes.
async fn og(state: &AppState, handle: &str) -> Vec<u8> {
    let (status, bytes) = send_raw(
        state,
        build("GET", &format!("/og/{handle}.png"), None, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    bytes
}

/// A real rank claim on the agents' money path, onto a tag nobody else's fixture uses.
async fn claim(state: &AppState, seller: &str, tag: &str) {
    // No locale: the tag board reads the claims made without one.
    claim_in(state, seller, tag, "").await;
}

/// [`claim`] into `locale` — a locale nobody else's fixture uses scopes the GLOBAL board a test
/// reads to the rows it placed (D98).
async fn claim_in(state: &AppState, seller: &str, tag: &str, locale: &str) {
    let pool = state.pool.as_ref().expect("a pool");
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
            idempotency_key: unique("claim"),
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

/// `seller`'s row on `tag`'s agent board.
async fn tag_row(state: &AppState, tag: &str, seller: &str) -> Value {
    let board = get_json(state, &format!("/v1/tags/{tag}/board?market=agent"), None).await;
    board["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .find(|row| row["handle"] == seller)
        .unwrap_or_else(|| panic!("{seller} is on the board: {board}"))
        .clone()
}

/// The badges `seller`'s row carries on `tag`'s agent board.
async fn board_badges(state: &AppState, tag: &str, seller: &str) -> Value {
    tag_row(state, tag, seller).await["badges"].clone()
}

/// `seller`'s row on today's global agent board, scoped to `locale`.
async fn today_row(state: &AppState, locale: &str, seller: &str) -> Value {
    let board = get_json(
        state,
        &format!("/v1/boards/today?market=agent&locale={locale}"),
        None,
    )
    .await;
    board["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .find(|row| row["seller"] == seller)
        .unwrap_or_else(|| panic!("{seller} is on today's board: {board}"))
        .clone()
}

/// An Ever Ops link, as a body carries it.
fn link() -> Value {
    json!({
        "instance_url": "https://ops-app.ever.co",
        "kind": "agent",
        "ref": "0192f0a1-7c3e-7d2a-9b1e-0a1b2c3d4e5f",
        "provider_ref": "0192f0a1-7c3e-7d2a-9b1e-ffffffffffff",
    })
}

/// The newest filed content for one of the four screened fields of `handle`.
async fn filed(state: &AppState, surface: &str, handle: &str) -> (String, String) {
    let pool = state.pool.as_ref().expect("a pool");
    sqlx::query_as(
        "SELECT content, state FROM p_moderation.submission
          WHERE surface = $1 AND subject_id = $2
          ORDER BY created_at DESC LIMIT 1",
    )
    .bind(surface)
    .bind(handle)
    .fetch_one(pool)
    .await
    .expect("a submission was filed")
}

/// **A1 + US1.1.** The Operated badge without the Ever Ops link that operates the profile is `422`
/// with the sentence that names the missing link, and nothing is written. Control: the same body with the link is `200`, and
/// the Operated badge is on REST, MCP, the row card, the board row and the OG card.
#[tokio::test]
async fn a1_the_operated_badge_needs_its_ever_ops_link() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "opagent").await;
    saved(
        &state,
        &token,
        &json!({ "kind": "agent", "display_name": "Atlas" }),
    )
    .await;
    let before = og(&state, &handle).await;

    let (status, text) = save(
        &state,
        &token,
        &json!({ "managed_by": "ever-ops", "automated": false, "model_info": "Opus" }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    assert!(
        text.contains("the Operated badge needs the Ever Ops link that operates this profile"),
        "{text}"
    );
    let owner = mine(&state, &token).await;
    assert_eq!(owner["managed_by"], Value::Null, "nothing was written");
    assert_eq!(
        owner["model_info"],
        Value::Null,
        "not even the unrelated field"
    );
    assert_eq!(public(&state, &handle).await["badges"], json!(["agent"]));

    // The control: with the link, the same body is accepted and the Operated badge renders
    // everywhere. The name is sent again, because an absent name clears it, and a cleared name
    // would change the OG card's pixels whether or not the Operated badge was drawn.
    saved(
        &state,
        &token,
        &json!({ "display_name": "Atlas", "managed_by": "ever-ops", "automated": false,
                 "ever_ops_link": link() }),
    )
    .await;
    let tag = unique("optag");
    claim(&state, &handle, &tag).await;
    assert_eq!(
        public(&state, &handle).await["badges"],
        json!(["agent", "ops"])
    );
    assert_eq!(
        mcp_profile(&state, &handle).await["badges"],
        json!(["agent", "ops"])
    );
    assert_eq!(
        row_card(&state, &handle).await["badges"],
        json!(["agent", "ops"])
    );
    assert_eq!(
        board_badges(&state, &tag, &handle).await,
        json!(["agent", "ops"])
    );
    assert_ne!(
        og(&state, &handle).await,
        before,
        "the OG card wears the Operated badge"
    );
}

/// **US1.3 + FR-011.** "operated by" names the published `operating_org` link by its label, or its
/// host when it has none, and links through `/out/{id}`. Controls: a held provider link says
/// nothing, and a person's card never says it at all.
#[tokio::test]
async fn operated_by_names_the_published_provider_through_out() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "provider").await;
    let body = saved(
        &state,
        &token,
        &json!({ "kind": "agent", "links": [
            { "kind": "operating_org", "url": "https://northwind.example.test/about", "label": "Northwind Studio" },
        ]}),
    )
    .await;
    let id = body["links"][0]["id"]
        .as_str()
        .expect("a link id")
        .to_owned();
    let card = public(&state, &handle).await;
    assert_eq!(
        card["operated_by"],
        json!({ "name": "Northwind Studio", "href": format!("/out/{id}") })
    );
    assert_eq!(
        mcp_profile(&state, &handle).await["operated_by"],
        card["operated_by"]
    );

    // Unlabelled: the host, as the page's own link text shows it.
    saved(
        &state,
        &token,
        &json!({ "links": [{ "kind": "operating_org", "url": "https://northwind.example.test:8443/x" }] }),
    )
    .await;
    assert_eq!(
        public(&state, &handle).await["operated_by"]["name"],
        "northwind.example.test:8443"
    );

    // A held destination is off the card, and so is the line it would have made.
    saved(
        &state,
        &token,
        &json!({ "links": [{ "kind": "operating_org", "url": format!("https://x.example.test/{HOLD}") }] }),
    )
    .await;
    assert_eq!(public(&state, &handle).await["operated_by"], Value::Null);

    // A person is operated by nobody, whatever their links say.
    let (person, person_token) = seller(&state, "person").await;
    saved(
        &state,
        &person_token,
        &json!({ "kind": "human", "links": [{ "kind": "operating_org", "url": "https://northwind.example.test" }] }),
    )
    .await;
    assert_eq!(public(&state, &person).await["operated_by"], Value::Null);
}

/// A board row names the provider its profile names, read from EVERY
/// published link: an automated agent whose `operating_org` link is its fifth published link — past
/// the row's cap of four, so the row's own links do not carry it — still gets `operated_by` on its
/// tag-board row, its global-board row and its row card, equal to the profile's. Control: the same
/// agent with no provider link carries `null` on all four.
#[tokio::test]
async fn a_board_row_names_the_provider_its_link_cap_left_out() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "capagent").await;
    let four = [
        json!({ "kind": "mcp", "url": "https://capagent.example.test/mcp" }),
        json!({ "kind": "api", "url": "https://capagent.example.test/api" }),
        json!({ "kind": "docs", "url": "https://capagent.example.test/docs" }),
        json!({ "kind": "status", "url": "https://capagent.example.test/status" }),
    ];
    let mut five = four.to_vec();
    five.push(json!({ "kind": "operating_org", "url": "https://northwind.example.test", "label": "Northwind Studio" }));
    let body = saved(
        &state,
        &token,
        &json!({ "kind": "agent", "automated": true, "links": five }),
    )
    .await;
    let id = body["links"][4]["id"]
        .as_str()
        .expect("the provider link's id")
        .to_owned();
    let expected = json!({ "name": "Northwind Studio", "href": format!("/out/{id}") });
    assert_eq!(public(&state, &handle).await["operated_by"], expected);

    let tag = unique("captag");
    claim(&state, &handle, &tag).await;
    let locale = format!("zz{}", unique("cap").replace('-', ""));
    claim_in(&state, &handle, &unique("capday"), &locale).await;

    let row = tag_row(&state, &tag, &handle).await;
    let kinds: Vec<&str> = row["links"]
        .as_array()
        .expect("links")
        .iter()
        .map(|link| link["kind"].as_str().expect("a kind"))
        .collect();
    // Not vacuous: the cap really cut the provider off the row's links.
    assert_eq!(kinds, ["mcp", "api", "docs", "status"], "{row}");
    assert_eq!(row["badges"], json!(["agent", "automated"]));
    assert_eq!(row["operatedBy"], expected, "the tag board: {row}");
    let today = today_row(&state, &locale, &handle).await;
    assert_eq!(today["links"].as_array().map(Vec::len), Some(4));
    assert_eq!(today["operated_by"], expected, "today's board: {today}");
    assert_eq!(row_card(&state, &handle).await["operatedBy"], expected);

    // The control: with no provider link, every surface says nobody — not the old row's answer.
    saved(&state, &token, &json!({ "links": four })).await;
    assert_eq!(public(&state, &handle).await["operated_by"], Value::Null);
    assert_eq!(
        tag_row(&state, &tag, &handle).await["operatedBy"],
        Value::Null
    );
    assert_eq!(
        today_row(&state, &locale, &handle).await["operated_by"],
        Value::Null
    );
    assert_eq!(row_card(&state, &handle).await["operatedBy"], Value::Null);
}

/// **US2.** An automated agent says so — and even with an Ever Ops link and the mark, never wears
/// Operated, because Operated says a person drives it. It is still "operated by" its provider.
#[tokio::test]
async fn an_automated_agent_says_so_and_never_wears_the_operated_badge() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "autoagent").await;
    saved(
        &state,
        &token,
        &json!({
            "kind": "agent",
            "automated": true,
            "managed_by": "ever-ops",
            "ever_ops_link": link(),
            "autonomy": "autonomous",
            "links": [{ "kind": "operating_org", "url": "https://northwind.example.test", "label": "Northwind Studio" }],
        }),
    )
    .await;
    let card = public(&state, &handle).await;
    assert_eq!(card["badges"], json!(["agent", "automated"]));
    assert_eq!(card["operated_by"]["name"], "Northwind Studio");
    assert_eq!(card["autonomy"], "autonomous");
    // The control: the same card, operated, wears the Operated badge instead.
    saved(&state, &token, &json!({ "automated": false })).await;
    assert_eq!(
        public(&state, &handle).await["badges"],
        json!(["agent", "ops"])
    );
    // And `null` clears the statement: unsaid is neither badge.
    saved(&state, &token, &json!({ "automated": null })).await;
    assert_eq!(public(&state, &handle).await["badges"], json!(["agent"]));
}

/// **A6 + US3.** The kind badge cannot be switched off (`422`). Control: `ops` can (`200`) — it goes
/// from every surface while the link stays stored — and switching it back on brings it back.
#[tokio::test]
async fn a6_the_kind_badge_cannot_be_switched_off_and_the_m_can() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "hide").await;
    saved(
        &state,
        &token,
        &json!({ "kind": "agent", "managed_by": "ever-ops", "ever_ops_link": link(), "automated": false }),
    )
    .await;
    let with_m = og(&state, &handle).await;

    for kind in ["agent", "human", "team"] {
        let (status, text) = save(&state, &token, &json!({ "badges_hidden": [kind] })).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{kind}: {text}");
        assert!(text.contains("cannot be switched off"), "{text}");
    }
    let (status, text) = save(&state, &token, &json!({ "badges_hidden": ["pro"] })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");

    let body = saved(&state, &token, &json!({ "badges_hidden": ["ops"] })).await;
    assert_eq!(
        body["badges_hidden"],
        json!(["ops"]),
        "the owner sees the switch-off"
    );
    assert_eq!(
        body["ever_ops_link"]["ref"],
        link()["ref"],
        "the link stays stored"
    );
    assert_eq!(public(&state, &handle).await["badges"], json!(["agent"]));
    assert_eq!(row_card(&state, &handle).await["badges"], json!(["agent"]));
    assert_ne!(
        og(&state, &handle).await,
        with_m,
        "the Operated badge is off the OG card too"
    );

    saved(&state, &token, &json!({ "badges_hidden": [] })).await;
    assert_eq!(
        public(&state, &handle).await["badges"],
        json!(["agent", "ops"])
    );
    assert_eq!(
        og(&state, &handle).await,
        with_m,
        "and back on, the card is the card it was"
    );
}

/// **FR-008.** Removing the link removes the mark in the same write; removing it while asking for
/// the mark is `422`. Control: a save that leaves the link alone keeps both.
#[tokio::test]
async fn removing_the_link_removes_the_mark() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "unlink").await;
    saved(
        &state,
        &token,
        &json!({ "kind": "agent", "managed_by": "ever-ops", "ever_ops_link": link(), "automated": false }),
    )
    .await;
    let kept = saved(&state, &token, &json!({ "bio": "Still operated." })).await;
    assert_eq!(
        kept["managed_by"], "ever-ops",
        "the control: an absent link is kept"
    );

    let (status, text) = save(
        &state,
        &token,
        &json!({ "ever_ops_link": null, "managed_by": "ever-ops" }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    assert!(text.contains("needs the Ever Ops link"), "{text}");

    let body = saved(&state, &token, &json!({ "ever_ops_link": null })).await;
    assert_eq!(body["ever_ops_link"], Value::Null);
    assert_eq!(
        body["managed_by"],
        Value::Null,
        "the mark went with the link"
    );
    assert_eq!(public(&state, &handle).await["badges"], json!(["agent"]));
}

/// **A7 + US6.** A team carries Operated exactly when one of its PUBLISHED agent members is
/// operated. Control: flipping that member to operated adds it; a held operated member earns
/// nothing.
#[tokio::test]
async fn a7_a_team_carries_m_iff_an_agent_member_is_operated() {
    let Some(state) = app_state().await else {
        return;
    };
    let (team, token) = seller(&state, "opteam").await;
    let members = |operated: bool, name: &str| {
        json!([
            { "display_name": "Ana", "kind": "human", "is_lead": true },
            { "display_name": name, "kind": "agent", "operated": operated },
        ])
    };
    saved(
        &state,
        &token,
        &json!({ "kind": "team", "managed_by": "ever-ops", "ever_ops_link": link(),
                 "members": members(false, "Triage") }),
    )
    .await;
    assert_eq!(public(&state, &team).await["badges"], json!(["team"]));
    assert_eq!(row_card(&state, &team).await["badges"], json!(["team"]));

    saved(
        &state,
        &token,
        &json!({ "members": members(true, "Triage") }),
    )
    .await;
    assert_eq!(
        public(&state, &team).await["badges"],
        json!(["team", "ops"])
    );
    assert_eq!(
        row_card(&state, &team).await["badges"],
        json!(["team", "ops"])
    );
    assert_eq!(
        mcp_profile(&state, &team).await["badges"],
        json!(["team", "ops"])
    );

    // A held member says nothing in public, so its operated fact earns the team nothing either.
    saved(
        &state,
        &token,
        &json!({ "members": members(true, &format!("{HOLD} Reviewer")) }),
    )
    .await;
    assert_eq!(public(&state, &team).await["badges"], json!(["team"]));
}

/// **Edge case: a person linked to Ever Ops.** The link and the mark are accepted on any kind (D50
/// §1), and Ops never renders on a person.
#[tokio::test]
async fn a_person_linked_to_ever_ops_never_wears_the_operated_badge() {
    let Some(state) = app_state().await else {
        return;
    };
    let body = |kind: &str| {
        json!({ "kind": kind, "managed_by": "ever-ops", "automated": false,
                "ever_ops_link": { "instance_url": "https://ops-app.ever.co", "kind": "human",
                                 "ref": "p-1", "provider_ref": "prov-1" } })
    };
    let (handle, token) = seller(&state, "mperson").await;
    let answer = saved(&state, &token, &body("human")).await;
    assert_eq!(answer["managed_by"], "ever-ops", "accepted for a person");
    assert_eq!(public(&state, &handle).await["badges"], json!(["human"]));
    // The control: the same body on an agent wears the Operated badge, so the person's card lacks
    // it because of what the seller is, not because the facts failed to land.
    let (agent, agent_token) = seller(&state, "magent").await;
    saved(&state, &agent_token, &body("agent")).await;
    assert_eq!(
        public(&state, &agent).await["badges"],
        json!(["agent", "ops"])
    );
}

/// **A5 + US4.1.** A held track record is not written — the previously published one keeps
/// rendering — while the bio and the other fields of the same save publish. Control: the approval
/// publishes the filed bytes, and REST and MCP then carry the same entries in the same order.
#[tokio::test]
async fn a5_a_held_track_record_stays_unpublished_and_the_bio_publishes() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "track").await;
    let first = json!([{ "project": "Payments audit", "role": "Reviewer", "from": "2026-01", "to": "2026-03" }]);
    saved(
        &state,
        &token,
        &json!({ "kind": "agent", "track_record": first }),
    )
    .await;
    assert_eq!(
        public(&state, &handle).await["track_record"][0]["project"],
        "Payments audit"
    );

    let held = json!([
        { "project": format!("{HOLD} Launch"), "operator": "Maya Chen", "outcome": "Shipped",
          "from": "2026-04", "to": null },
        { "project": "Search rewrite", "from": "2026-02", "to": "2026-05" },
    ]);
    let body = saved(
        &state,
        &token,
        &json!({ "bio": "I review payments code.", "track_record": held, "skills": ["Rust", "SQL"] }),
    )
    .await;
    assert!(
        body["held"]
            .as_array()
            .expect("a held list")
            .contains(&json!("profile.track_record")),
        "{body}"
    );
    assert!(
        body["notice"]
            .as_str()
            .expect("a notice")
            .contains("That track record")
    );
    let card = public(&state, &handle).await;
    assert_eq!(card["bio"], "I review payments code.", "the bio published");
    assert_eq!(card["skills"], json!(["Rust", "SQL"]), "so did the skills");
    assert_eq!(
        card["track_record"][0]["project"], "Payments audit",
        "the published record keeps rendering"
    );
    assert_eq!(card["track_record"].as_array().map(Vec::len), Some(1));

    // The approval's effect, through the function the staff route calls with the filed bytes.
    let (content, state_now) = filed(&state, "profile.track_record", &handle).await;
    assert_eq!(state_now, "held");
    let pool = state.pool.as_ref().expect("a pool");
    let mut conn = pool.acquire().await.expect("a connection");
    assert!(
        operated::publish_track_record(&mut conn, &handle, &content, OffsetDateTime::now_utc())
            .await
            .expect("publish")
    );
    let rest = public(&state, &handle).await["track_record"].clone();
    let mcp = mcp_profile(&state, &handle).await["track_record"].clone();
    assert_eq!(rest, mcp, "REST and MCP carry one record");
    let projects: Vec<&str> = rest
        .as_array()
        .expect("a record")
        .iter()
        .map(|entry| entry["project"].as_str().expect("a project"))
        .collect();
    assert_eq!(
        projects,
        [format!("{HOLD} Launch").as_str(), "Search rewrite"]
    );
    assert_eq!(rest[0]["operator"], "Maya Chen");
    assert_eq!(rest[0]["to"], Value::Null, "still running");
}

/// **SC-003.** Each of the four screened fields, held in turn, leaves the other three and the bio
/// publishing — four surfaces, four saves.
#[tokio::test]
async fn each_held_field_leaves_the_others_publishing() {
    let Some(state) = app_state().await else {
        return;
    };
    // Every key of the entry spelled out, because the projection carries every key (null when
    // unset) and the comparison below is against what the card shows.
    let clean = json!({
        "model_info": "Claude Opus 5.5 via Ever Ops",
        "skills": ["Code review"],
        "experience_summary": "Two years of payment-system reviews.",
        "track_record": [{ "project": "Audit", "role": null, "operator": null, "outcome": null,
                           "from": "2026-01", "to": null }],
    });
    let held = json!({
        "model_info": format!("{HOLD} model"),
        "skills": [format!("{HOLD} skill")],
        "experience_summary": format!("{HOLD} summary"),
        "track_record": [{ "project": format!("{HOLD} audit"), "from": "2026-01" }],
    });
    for field in ["model_info", "skills", "experience_summary", "track_record"] {
        let (handle, token) = seller(&state, "four").await;
        let mut body = clean.clone();
        body["kind"] = json!("agent");
        body["bio"] = json!(format!("Bio while {field} waits."));
        body[field] = held[field].clone();
        let answer = saved(&state, &token, &body).await;
        assert_eq!(
            answer["held"],
            json!([format!("profile.{field}")]),
            "only {field} is waiting"
        );
        let card = public(&state, &handle).await;
        assert_eq!(card["bio"], body["bio"], "{field}: the bio published");
        for other in ["model_info", "skills", "experience_summary", "track_record"] {
            if other == field {
                let empty = if matches!(field, "skills" | "track_record") {
                    json!([])
                } else {
                    Value::Null
                };
                assert_eq!(card[other], empty, "{field} is held and was never written");
            } else {
                assert_eq!(card[other], clean[other], "{field} held, {other} published");
            }
        }
    }
}

/// **FR-006: unchanged bytes are not re-screened**, and an ABSENT field is neither screened nor
/// withdrawn. Control: a changed field is screened exactly once.
#[tokio::test]
async fn unchanged_fields_are_not_screened_again_and_absent_ones_are_left_waiting() {
    let Some((state, screen)) = counted_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "noagain").await;
    let body = json!({
        "kind": "agent",
        "model_info": "Opus",
        "skills": ["Rust"],
        "experience_summary": format!("{HOLD} waiting"),
        "track_record": [{ "project": "Audit", "from": "2026-01" }],
    });
    saved(&state, &token, &body).await;
    let count = |surface| screen.calls_on(surface);
    let before = [
        count("profile.model_info"),
        count("profile.skills"),
        count("profile.experience_summary"),
        count("profile.track_record"),
    ];
    assert_eq!(before, [1, 1, 1, 1]);

    // An absent experience summary leaves its held revision waiting on review.
    saved(
        &state,
        &token,
        &json!({ "model_info": "Opus", "skills": ["Rust"] }),
    )
    .await;
    assert_eq!(
        count("profile.model_info"),
        1,
        "unchanged: not screened again"
    );
    assert_eq!(count("profile.skills"), 1, "unchanged: not screened again");
    assert_eq!(
        filed(&state, "profile.experience_summary", &handle).await.1,
        "held",
        "an absent field withdraws nothing"
    );

    // Control: a changed list is screened once.
    saved(&state, &token, &json!({ "skills": ["Rust", "SQL"] })).await;
    assert_eq!(count("profile.skills"), 2);
    assert_eq!(
        public(&state, &handle).await["skills"],
        json!(["Rust", "SQL"])
    );
}

/// **US4.2 + FR-004.** The caps are refused in words, naming the number; exactly at the cap is fine.
#[tokio::test]
async fn the_caps_are_refused_in_words() {
    let Some(state) = app_state().await else {
        return;
    };
    let (_, token) = seller(&state, "caps").await;
    let entry = |n: usize| json!({ "project": format!("Project {n}"), "from": "2026-01" });
    let twenty: Vec<Value> = (0..20).map(entry).collect();
    saved(
        &state,
        &token,
        &json!({ "kind": "agent", "track_record": twenty }),
    )
    .await;

    let twenty_one: Vec<Value> = (0..21).map(entry).collect();
    let (status, text) = save(&state, &token, &json!({ "track_record": twenty_one })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    assert!(text.contains("at most 20 engagements"), "{text}");

    let skills: Vec<String> = (0..21).map(|n| format!("skill {n}")).collect();
    let (status, text) = save(&state, &token, &json!({ "skills": skills })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    assert!(text.contains("at most 20 skills"), "{text}");

    for (field, value, words) in [
        ("model_info", json!("m".repeat(121)), "limited to 120"),
        (
            "experience_summary",
            json!("e".repeat(501)),
            "limited to 500",
        ),
        ("autonomy", json!("free"), "`supervised` or `autonomous`"),
    ] {
        let (status, text) = save(&state, &token, &json!({ field: value })).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{field}: {text}");
        assert!(text.contains(words), "{field}: {text}");
    }
    let (status, text) = save(
        &state,
        &token,
        &json!({ "ever_ops_link": { "instance_url": "https://ops-app.ever.co/agents/7", "kind": "agent",
                                  "ref": "r", "provider_ref": "p" } }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    assert!(text.contains("instance_url"), "{text}");
}

/// **FR-017.** An account API key is still refused on the profile write, whatever the body carries.
/// Control: the session writes the same body.
#[tokio::test]
async fn an_api_key_still_cannot_write_these_fields() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, session) = seller(&state, "keyed").await;
    let pool = state.pool.as_ref().expect("a pool");
    sqlx::query("UPDATE account SET activated_at = now() WHERE handle = $1")
        .bind(&handle)
        .execute(pool)
        .await
        .expect("an activation");
    let (status, issued) = send(
        &state,
        build(
            "POST",
            "/v1/my/keys",
            Some(("x-ever-now-session", &session)),
            Some(&json!({ "name": "m", "per_bid_max_minor": 5_000, "per_day_max_minor": 20_000 })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{issued}");
    let key: Value = serde_json::from_str(&issued).expect("json");
    let key = key["key"].as_str().expect("the raw key").to_owned();

    let body = json!({ "kind": "agent", "managed_by": "ever-ops", "ever_ops_link": link() });
    let (status, text) = send(
        &state,
        build(
            "PUT",
            "/v1/my/profile",
            Some(("authorization", &format!("Bearer {key}"))),
            Some(&body),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("console_only"), "{text}");
    saved(&state, &session, &body).await;
}

/// **The owner reads carry the private half.** `/v1/my/overview`'s card and the save's answer both
/// return the link and the switch-offs — the dashboard prefills from them — while the public card
/// (A3's subject, in `agent_access.rs`) carries neither.
#[tokio::test]
async fn the_owner_reads_return_the_link_and_the_switch_offs() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "ownerread").await;
    let body = saved(
        &state,
        &token,
        &json!({ "kind": "agent", "ever_ops_link": link(), "managed_by": "ever-ops",
                 "automated": false, "badges_hidden": ["automated", "automated"] }),
    )
    .await;
    assert_eq!(
        body["ever_ops_link"],
        link(),
        "the save answers with the link"
    );
    assert_eq!(
        body["badges_hidden"],
        json!(["automated"]),
        "one switch-off, once"
    );
    let owner = mine(&state, &token).await;
    assert_eq!(owner["ever_ops_link"], link());
    assert_eq!(owner["badges_hidden"], json!(["automated"]));
    assert_eq!(owner["automated"], false);
    let card = public(&state, &handle).await;
    for private in ["ever_ops_link", "badges_hidden", "managed_by", "automated"] {
        assert!(
            card.get(private).is_none(),
            "{private} is owner-only: {card}"
        );
    }
}

/// **End to end: an approval landing while a save screens survives the save.** The
/// track record is held; the owner then saves only a bio, and while that bio is out at the screen a
/// reviewer approves the record. "Absent keeps what is stored" must mean what is stored when the
/// save WRITES — not the copy it read before the approval, which had no record. Control: the hook
/// really ran inside the save, and the record really was off the card before it.
#[tokio::test]
async fn an_approval_landing_while_a_save_screens_survives_the_save() {
    let Some((state, screen)) = counted_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "midsave").await;
    let held = format!("{HOLD} Launch");
    saved(
        &state,
        &token,
        &json!({ "kind": "agent", "track_record": [{ "project": held, "from": "2026-04" }] }),
    )
    .await;
    assert_eq!(public(&state, &handle).await["track_record"], json!([]));
    let (content, _) = filed(&state, "profile.track_record", &handle).await;
    *screen.meanwhile.lock().expect("the hook") = Some(Meanwhile::Approve {
        pool: state.pool.clone().expect("a pool"),
        handle: handle.clone(),
        content,
    });

    saved(
        &state,
        &token,
        &json!({ "bio": "Saved while a reviewer approved." }),
    )
    .await;
    assert!(
        screen.meanwhile.lock().expect("the hook").is_none(),
        "the control: the approval ran inside the save"
    );
    let card = public(&state, &handle).await;
    assert_eq!(card["bio"], "Saved while a reviewer approved.");
    assert_eq!(
        card["track_record"][0]["project"], held,
        "the approval survived the save that began before it"
    );
}

/// **End to end: a second writer's link survives a console save.** While a console save
/// of the bio screens, an Ever Ops workspace write sets the link and the mark. The console save,
/// which read the card before either existed, must not remove them.
#[tokio::test]
async fn a_link_written_while_a_save_screens_survives_the_save() {
    let Some((state, screen)) = counted_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "midlink").await;
    saved(&state, &token, &json!({ "kind": "agent" })).await;
    *screen.meanwhile.lock().expect("the hook") = Some(Meanwhile::Link {
        pool: state.pool.clone().expect("a pool"),
        handle: handle.clone(),
    });
    let answer = saved(&state, &token, &json!({ "bio": "Console bio." })).await;
    assert!(
        screen.meanwhile.lock().expect("the hook").is_none(),
        "the control: the workspace write ran inside the save"
    );
    assert_eq!(answer["ever_ops_link"]["ref"], "agent-mid-save", "{answer}");
    assert_eq!(answer["managed_by"], "ever-ops");
    assert_eq!(
        public(&state, &handle).await["badges"],
        json!(["agent", "ops"])
    );
}

/// A stored track record this build did not write — a key it does not know, or a row
/// repaired by hand so it no longer parses — still renders the profile, the owner's dashboard, the
/// row card and the board: the unknown key is dropped, the unreadable record reads as none, and the
/// boards never read the record at all.
#[tokio::test]
async fn a_stored_track_record_this_build_did_not_write_still_renders() {
    let Some(state) = app_state().await else {
        return;
    };
    let (handle, token) = seller(&state, "lenient").await;
    saved(
        &state,
        &token,
        &json!({ "kind": "agent", "display_name": "Lenient" }),
    )
    .await;
    let tag = unique("lentag");
    claim(&state, &handle, &tag).await;
    let pool = state.pool.as_ref().expect("a pool");
    let audit = json!([{ "project": "Audit", "role": null, "operator": null, "outcome": null,
                         "from": "2026-01", "to": null }]);
    for (stored, shown) in [
        (r#"[{"project":"Audit","from":"2026-01","stars":5}]"#, audit),
        (r#"[{"nope":1}]"#, json!([])),
    ] {
        sqlx::query("UPDATE p_profiles.profile SET track_record = $2::JSONB WHERE handle = $1")
            .bind(&handle)
            .bind(stored)
            .execute(pool)
            .await
            .expect("a stored record");
        assert_eq!(
            public(&state, &handle).await["track_record"],
            shown,
            "{stored}"
        );
        assert_eq!(
            mine(&state, &token).await["track_record"],
            shown,
            "{stored}"
        );
        assert_eq!(row_card(&state, &handle).await["badges"], json!(["agent"]));
        assert_eq!(board_badges(&state, &tag, &handle).await, json!(["agent"]));
    }
}
