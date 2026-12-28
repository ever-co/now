// SPDX-License-Identifier: Apache-2.0
//! **Team profiles: a third seller kind with a member list (spec 030, D116).**
//!
//! The acceptance rows A1–A4, A6, A8 and A9 on real Postgres, each beside the control that proves
//! it can fail (A5 is the web's projection-parity test; A7 lives with the staff harness in
//! `staff_ops.rs`). The screen is a fake that holds any text carrying [`HOLD`], so one member can
//! be held while the rest of the same list publishes.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::atomic::{AtomicU64, Ordering};

use async_trait::async_trait;
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use ever_now_api::{AppState, plugins, router};
use ever_now_auth::{claim_handle, create_session, issue_login, verify_login};
use ever_now_db::{PgPool, apply as apply_migrations, connect};
use ever_now_moderation_api::{Category, ModerationScreen, ScreenRequest, Verdict};
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use sqlx::Acquire as _;
use time::OffsetDateTime;
use tower::ServiceExt as _;

/// The marker the fake screen holds on.
const HOLD: &str = "HOLDME";

/// Holds any submission carrying [`HOLD`]; passes everything else; counts the member texts it was
/// asked about, so "not screened again" is checkable rather than assumed.
#[derive(Debug, Default)]
struct HoldsMarked {
    member_calls: AtomicU64,
}

#[async_trait]
impl ModerationScreen for HoldsMarked {
    async fn screen(&self, request: &ScreenRequest) -> Verdict {
        if request.surface == ever_now_moderation_api::Surface::TeamMember {
            self.member_calls.fetch_add(1, Ordering::SeqCst);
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

async fn app_state() -> Option<AppState> {
    Some(counted_state().await?.0)
}

/// The state, and the screen behind it so a test can read its count.
async fn counted_state() -> Option<(AppState, std::sync::Arc<HoldsMarked>)> {
    let mut state = AppState::new(Hub::new()).with_pool(pool().await?);
    state.require_auth = true;
    let screen = std::sync::Arc::new(HoldsMarked::default());
    let state = state.with_screen(Some(screen.clone()), Some("test-policy".to_owned()));
    Some((state, screen))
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
    let bytes = axum::body::to_bytes(response.into_body(), 512 * 1024)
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

async fn save(state: &AppState, token: &str, body: &Value) -> (StatusCode, String) {
    send(
        state,
        build("PUT", "/v1/my/profile", Some(token), Some(body)),
    )
    .await
}

async fn saved(state: &AppState, token: &str, body: &Value) -> Value {
    let (status, text) = save(state, token, body).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    serde_json::from_str(&text).expect("json")
}

async fn public(state: &AppState, handle: &str) -> Value {
    let (status, body) = send(
        state,
        build("GET", &format!("/v1/profiles/{handle}"), None, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_str(&body).expect("json")
}

async fn row_card(state: &AppState, handle: &str) -> Value {
    let (status, body) = send(
        state,
        build("GET", &format!("/v1/boards/cards/{handle}"), None, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_str(&body).expect("json")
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

fn names(members: &Value) -> Vec<String> {
    members
        .as_array()
        .expect("a member list")
        .iter()
        .map(|member| {
            member
                .get("display_name")
                .or_else(|| member.get("displayName"))
                .and_then(Value::as_str)
                .expect("a name")
                .to_owned()
        })
        .collect()
}

fn four_members(linked: &str) -> Value {
    json!([
        { "display_name": "Ana Ruiz", "role": "Accountable lead", "kind": "human", "is_lead": true },
        { "display_name": "Ben Ode", "kind": "human", "handle": linked },
        { "display_name": "Reviewer", "kind": "agent", "operated": true, "handle": unique("nobody") },
        { "display_name": "Triage", "kind": "agent", "operated": false },
    ])
}

/// **A1 + US1.1.** A team is declared once, stores its members in the submitted order, keeps its
/// kind when a save omits it, and refuses another kind. Control: a declared human saving `agent` is
/// refused the same way, so the refusal is the write-once rule and not something team-specific.
#[tokio::test]
async fn a_team_is_declared_once_with_its_members_in_order() {
    let Some(state) = app_state().await else {
        return;
    };
    let (member, _) = seller(&state, "ben").await;
    let (team, token) = seller(&state, "team").await;

    let body = saved(
        &state,
        &token,
        &json!({ "kind": "team", "display_name": "JS Ninjas", "members": four_members(&member) }),
    )
    .await;
    assert_eq!(body["kind"], "team");
    assert_eq!(
        names(&body["members"]),
        ["Ana Ruiz", "Ben Ode", "Reviewer", "Triage"]
    );

    let card = public(&state, &team).await;
    assert_eq!(card["kind"], "team");
    assert_eq!(
        names(&card["members"]),
        ["Ana Ruiz", "Ben Ode", "Reviewer", "Triage"]
    );
    assert_eq!(card["members"][0]["is_lead"], true);
    assert_eq!(card["members"][2]["operated"], true);
    assert_eq!(card["members"][3]["operated"], false);
    assert_eq!(card["members"][0]["operated"], Value::Null);

    // Omitting `kind` keeps the declaration, and omitting `members` keeps the list.
    let body = saved(&state, &token, &json!({ "bio": "We ship JavaScript." })).await;
    assert_eq!(body["kind"], "team");
    assert_eq!(names(&body["members"]).len(), 4, "an absent list is kept");

    let (status, text) = save(&state, &token, &json!({ "kind": "agent" })).await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert!(text.contains("seller_kind_mismatch"), "{text}");

    // Control: the same rule, unchanged, for a person.
    let (_, human) = seller(&state, "human").await;
    saved(&state, &human, &json!({ "kind": "human" })).await;
    let (status, text) = save(&state, &human, &json!({ "kind": "agent" })).await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert!(text.contains("seller_kind_mismatch"), "{text}");
}

/// **A2 + A9 (FR-016).** A member's handle links only when it is, right now, a live seller page.
/// A handle nobody holds, a retired handle and a reserved word all render inline; the live one is
/// the control that proves `href` is ever set.
#[tokio::test]
async fn a_member_links_only_to_a_live_seller_page() {
    let Some(state) = app_state().await else {
        return;
    };
    let (live, _) = seller(&state, "live").await;
    let (retired, _) = seller(&state, "gone").await;
    let pool = state.pool.as_ref().expect("a pool");
    sqlx::query("INSERT INTO handle_retirement (handle) VALUES ($1)")
        .bind(&retired)
        .execute(pool)
        .await
        .expect("retire");
    let (team, token) = seller(&state, "links").await;
    // Drawn fresh, so no other run can have claimed it in a shared database.
    let nobody = unique("nobody");

    saved(
        &state,
        &token,
        &json!({ "kind": "team", "members": [
            { "display_name": "Live", "kind": "human", "handle": live },
            { "display_name": "Nobody", "kind": "human", "handle": nobody },
            { "display_name": "Retired", "kind": "human", "handle": retired },
            { "display_name": "Reserved", "kind": "agent", "handle": "api" },
            { "display_name": "No handle", "kind": "agent" },
        ]}),
    )
    .await;

    let card = public(&state, &team).await;
    let hrefs: Vec<Value> = card["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| member["href"].clone())
        .collect();
    assert_eq!(
        hrefs,
        [
            json!(format!("/@{live}")),
            Value::Null,
            Value::Null,
            Value::Null,
            Value::Null
        ]
    );
    // Stored by value: the unheld handle is still on the card, just not as a link.
    assert_eq!(card["members"][1]["handle"], json!(nobody));
}

/// **A3 (FR-014).** A team may serve several buyers at once; a person still may not.
#[tokio::test]
async fn a_team_may_serve_several_buyers_at_once_and_a_person_still_may_not() {
    let Some(state) = app_state().await else {
        return;
    };
    let (_, token) = seller(&state, "busy").await;
    let body = saved(&state, &token, &json!({ "kind": "team", "concurrency": 3 })).await;
    assert_eq!(body["concurrency"], 3);

    let (_, human) = seller(&state, "solo").await;
    let (status, text) = save(
        &state,
        &human,
        &json!({ "kind": "human", "concurrency": 2 }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    assert!(text.contains("a person cannot be in two"), "{text}");
}

/// **A4 (FR-021).** A team's handle is a handle like any other: a reserved word cannot be claimed
/// for one. Control: an ordinary name is claimable.
#[tokio::test]
async fn a_reserved_word_is_never_a_team_handle() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool");
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    let issued = issue_login(
        &mut tx,
        &format!("{}@example.test", unique("reserved")),
        "http://web.test/login/verify",
        now,
    )
    .await
    .expect("a login");
    let account = verify_login(&mut tx, &issued.raw, now)
        .await
        .expect("a verification");
    // The claim is where a team's handle is checked, exactly as anybody's is.
    assert!(claim_handle(&mut tx, &account.id, "api").await.is_err());
    tx.rollback().await.expect("rollback");
    // Control: an ordinary, unclaimed name goes through, and becomes a team.
    let (_, token) = seller(&state, "teamname").await;
    let body = saved(&state, &token, &json!({ "kind": "team" })).await;
    assert_eq!(body["kind"], "team");
}

/// **A8 (FR-012) and US3.3.** A member list on a person or an agent is refused; the same list on a
/// team is accepted. An agent marked lead is refused in the sentence the spec names.
#[tokio::test]
async fn members_belong_to_a_team_and_its_lead_is_a_person() {
    let Some(state) = app_state().await else {
        return;
    };
    let list = json!([{ "display_name": "Ana", "kind": "human" }]);

    let (_, human) = seller(&state, "notteam").await;
    let (status, text) = save(&state, &human, &json!({ "kind": "human", "members": list })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    assert!(text.contains("only a team has members"), "{text}");
    // An EMPTY list is not a claim, so a person may send one.
    saved(&state, &human, &json!({ "kind": "human", "members": [] })).await;

    let (_, team) = seller(&state, "isteam").await;
    saved(&state, &team, &json!({ "kind": "team", "members": list })).await;

    let (status, text) = save(
        &state,
        &team,
        &json!({ "members": [{ "display_name": "Bot", "kind": "agent", "is_lead": true }] }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    assert!(text.contains("the lead of a team is a person"), "{text}");
}

/// **A6 + US1.5 (FR-013).** A held member is stored, shown to its owner as held, and absent from
/// the REST card, MCP `get_profile` and the board row card — while the rest of the same list
/// publishes. Control: once approved, the same member is on all three.
#[tokio::test]
async fn a_held_member_is_off_every_public_surface_until_approved() {
    let Some(state) = app_state().await else {
        return;
    };
    let (team, token) = seller(&state, "held").await;
    let body = saved(
        &state,
        &token,
        &json!({ "kind": "team", "members": [
            { "display_name": "Ana", "kind": "human" },
            { "display_name": format!("{HOLD} Bot"), "kind": "agent" },
            { "display_name": "Cy", "kind": "human" },
        ]}),
    )
    .await;
    // The owner sees all three, the held one marked.
    assert_eq!(names(&body["members"]).len(), 3);
    assert_eq!(body["members"][1]["held"], true);
    assert_eq!(body["members"][0]["held"], false);

    let rest = public(&state, &team).await;
    let mcp = mcp_profile(&state, &team).await;
    let card = row_card(&state, &team).await;
    assert_eq!(names(&rest["members"]), ["Ana", "Cy"]);
    assert_eq!(names(&mcp["members"]), ["Ana", "Cy"]);
    assert_eq!(names(&card["members"]), ["Ana", "Cy"]);
    assert_eq!(card["kind"], "team", "the row card answers for a team");
    assert!(
        rest["members"][0].get("held").is_none(),
        "held is owner-only"
    );

    // The approval's effect, through the function the staff route calls with the filed bytes.
    let pool = state.pool.as_ref().expect("a pool");
    let subject = ever_now_plugin_profiles::members::subject(&team, 1);
    let content: String = sqlx::query_scalar(
        "SELECT content FROM p_moderation.submission
          WHERE surface = 'profile.team_member' AND subject_id = $1
          ORDER BY created_at DESC LIMIT 1",
    )
    .bind(&subject)
    .fetch_one(pool)
    .await
    .expect("the held member was filed for review");
    let mut conn = pool.acquire().await.expect("a connection");
    let published = ever_now_plugin_profiles::members::publish_member(
        &mut conn,
        &subject,
        &content,
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("publish");
    assert!(published);

    let after = [
        public(&state, &team).await["members"].clone(),
        mcp_profile(&state, &team).await["members"].clone(),
        row_card(&state, &team).await["members"].clone(),
    ];
    for members in &after {
        assert_eq!(
            names(members),
            ["Ana", format!("{HOLD} Bot").as_str(), "Cy"]
        );
    }
}

/// A person and an agent carry no `members` key on the REST card, and `null` on the row card whose
/// contract names every key. The team arm above is the control.
#[tokio::test]
async fn a_person_carries_no_member_list() {
    let Some(state) = app_state().await else {
        return;
    };
    for kind in ["agent", "human"] {
        let (handle, token) = seller(&state, "plain").await;
        saved(
            &state,
            &token,
            &json!({ "kind": kind, "display_name": "Plain" }),
        )
        .await;
        assert!(
            public(&state, &handle).await.get("members").is_none(),
            "{kind}"
        );
        assert_eq!(
            row_card(&state, &handle).await["members"],
            Value::Null,
            "{kind}"
        );
    }
}

/// The state of the newest submission for one member subject.
async fn submission_state(state: &AppState, subject: &str) -> Option<String> {
    let pool = state.pool.as_ref().expect("a pool");
    sqlx::query_scalar(
        "SELECT state FROM p_moderation.submission
          WHERE surface = 'profile.team_member' AND subject_id = $1
          ORDER BY created_at DESC LIMIT 1",
    )
    .bind(subject)
    .fetch_optional(pool)
    .await
    .expect("a submission read")
}

/// **FR-013, the position guard.** A list is rewritten wholesale, so the position a held member was
/// filed under may later hold somebody else. Approving the OLD words must publish nothing there.
/// Control: approving the words the position actually holds does publish.
#[tokio::test]
async fn an_approval_publishes_nothing_once_the_position_holds_other_words() {
    let Some(state) = app_state().await else {
        return;
    };
    let (team, token) = seller(&state, "moved").await;
    let held = format!("{HOLD} First");
    saved(
        &state,
        &token,
        &json!({ "kind": "team", "members": [{ "display_name": held, "kind": "human" }] }),
    )
    .await;
    let subject = ever_now_plugin_profiles::members::subject(&team, 0);
    let old_words = ever_now_plugin_profiles::members::screened_text(&held, None, None);

    // Position 0 now holds different (also held) words.
    let other = format!("{HOLD} Second");
    saved(
        &state,
        &token,
        &json!({ "members": [{ "display_name": other, "kind": "human" }] }),
    )
    .await;

    let pool = state.pool.as_ref().expect("a pool");
    let mut conn = pool.acquire().await.expect("a connection");
    let now = OffsetDateTime::now_utc();
    let published =
        ever_now_plugin_profiles::members::publish_member(&mut conn, &subject, &old_words, now)
            .await
            .expect("publish");
    assert!(!published, "the old words must not publish the new member");
    assert!(names(&public(&state, &team).await["members"]).is_empty());

    let new_words = ever_now_plugin_profiles::members::screened_text(&other, None, None);
    let published =
        ever_now_plugin_profiles::members::publish_member(&mut conn, &subject, &new_words, now)
            .await
            .expect("publish");
    assert!(
        published,
        "the control: the words actually there do publish"
    );
    assert_eq!(
        names(&public(&state, &team).await["members"]),
        [other.as_str()]
    );
}

/// **Withdrawal.** A held member the provider edits has nobody behind it any more: its open
/// submission is superseded, so a reviewer cannot publish it days later. Control: a held member
/// left as it was keeps its open submission.
#[tokio::test]
async fn editing_a_held_member_withdraws_its_submission() {
    let Some(state) = app_state().await else {
        return;
    };
    let (team, token) = seller(&state, "withdraw").await;
    saved(
        &state,
        &token,
        &json!({ "kind": "team", "members": [
            { "display_name": format!("{HOLD} Edited"), "kind": "human" },
            { "display_name": format!("{HOLD} Kept"), "kind": "human" },
        ]}),
    )
    .await;
    let edited = ever_now_plugin_profiles::members::subject(&team, 0);
    let kept = ever_now_plugin_profiles::members::subject(&team, 1);
    assert_eq!(
        submission_state(&state, &edited).await.as_deref(),
        Some("held")
    );

    saved(
        &state,
        &token,
        &json!({ "members": [
            { "display_name": "Now clean", "kind": "human" },
            { "display_name": format!("{HOLD} Kept"), "kind": "human" },
        ]}),
    )
    .await;
    let pool = state.pool.as_ref().expect("a pool");
    let open_for_old: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM p_moderation.submission
          WHERE surface = 'profile.team_member' AND subject_id = $1 AND state = 'held'
            AND content LIKE $2",
    )
    .bind(&edited)
    .bind(format!("{HOLD} Edited%"))
    .fetch_one(pool)
    .await
    .expect("count");
    assert_eq!(
        open_for_old, 0,
        "the edited member's held words were withdrawn"
    );
    assert_eq!(
        submission_state(&state, &kept).await.as_deref(),
        Some("held"),
        "the control: an unchanged held member is still waiting on review"
    );
}

/// **FR-013, not re-screened.** Reordering published members, moving the lead mark and resaving an
/// unchanged held member ask the screen nothing, and publication survives the reorder. Control: a
/// genuinely new member is screened exactly once.
#[tokio::test]
async fn unchanged_member_words_are_not_screened_again() {
    let Some((state, screen)) = counted_state().await else {
        return;
    };
    let (team, token) = seller(&state, "reorder").await;
    let held = format!("{HOLD} Waiting");
    saved(
        &state,
        &token,
        &json!({ "kind": "team", "members": [
            { "display_name": "Ana", "kind": "human" },
            { "display_name": "Ben", "kind": "human" },
            { "display_name": held, "kind": "agent" },
        ]}),
    )
    .await;
    let before = screen.member_calls.load(Ordering::SeqCst);

    saved(
        &state,
        &token,
        &json!({ "members": [
            { "display_name": "Ben", "kind": "human", "is_lead": true },
            { "display_name": "Ana", "kind": "human" },
            { "display_name": held, "kind": "agent" },
        ]}),
    )
    .await;
    assert_eq!(
        screen.member_calls.load(Ordering::SeqCst),
        before,
        "nothing new was screened"
    );
    assert_eq!(
        names(&public(&state, &team).await["members"]),
        ["Ben", "Ana"]
    );

    // Control: one new member, one call.
    saved(
        &state,
        &token,
        &json!({ "members": [
            { "display_name": "Ben", "kind": "human", "is_lead": true },
            { "display_name": "Ana", "kind": "human" },
            { "display_name": held, "kind": "agent" },
            { "display_name": "Cy", "kind": "human" },
        ]}),
    )
    .await;
    assert_eq!(screen.member_calls.load(Ordering::SeqCst), before + 1);
}

/// An empty list clears a team's members; an absent one keeps them (the A1 arm is its control).
#[tokio::test]
async fn an_empty_member_list_clears_a_team() {
    let Some(state) = app_state().await else {
        return;
    };
    let (team, token) = seller(&state, "clear").await;
    saved(
        &state,
        &token,
        &json!({ "kind": "team", "members": [{ "display_name": "Ana", "kind": "human" }] }),
    )
    .await;
    assert_eq!(names(&public(&state, &team).await["members"]), ["Ana"]);
    saved(&state, &token, &json!({ "members": [] })).await;
    assert_eq!(public(&state, &team).await["members"], json!([]));
}

/// A rank claim, as the console sends one.
async fn claim(
    state: &AppState,
    token: &str,
    seller: &str,
    tag: &str,
    market: &str,
) -> (StatusCode, String) {
    send(
        state,
        build(
            "POST",
            &format!("/v1/tags/{tag}/claims"),
            Some(token),
            Some(&json!({
                "seller": seller,
                "amount_minor": 500,
                "currency": "USD",
                "market": market,
                "locale": "",
                "idempotency_key": unique("claim"),
            })),
        ),
    )
    .await
}

/// **A team ranks on the Teams board and on no other (spec 032 FR-004, D118).** A team's claim on
/// `human` or `agent` is refused in words naming the Teams board, before any tag is screened; its
/// claim on `team` lands.
///
/// Until Feature 032 this test was `a_team_cannot_buy_rank_until_teams_have_a_board`, and it
/// asserted that all three markets refused a team — `team` included, because no team board
/// existed and a claim on it could never succeed. Spec 032 opens that board, so the `team` arm is
/// now the control that lands, and the other two keep refusing, now with the board to use.
/// Control on the kind: an agent's claim is not refused as a team.
#[tokio::test]
async fn a_team_buys_rank_on_the_teams_board_and_on_no_other() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool");
    let (team, token) = seller(&state, "rank").await;
    saved(&state, &token, &json!({ "kind": "team" })).await;
    for market in ["human", "agent"] {
        let tag = unique("teamtag");
        let (status, body) = claim(&state, &token, &team, &tag, market).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{market}: {body}");
        assert!(body.contains("is a team"), "{market}: {body}");
        let problem: Value = serde_json::from_str(&body).expect("a problem document");
        assert!(
            problem["detail"]
                .as_str()
                .is_some_and(|detail| detail.contains(r#""market": "team""#)),
            "{market}: the refusal names the board to use: {body}"
        );
        let filed: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM p_moderation.submission
              WHERE surface = 'tag.name' AND content = $1",
        )
        .bind(&tag)
        .fetch_one(pool)
        .await
        .expect("count");
        assert_eq!(
            filed, 0,
            "{market}: no tag was queued for a claim refused before the screen"
        );
    }
    let (status, body) = claim(&state, &token, &team, &unique("teamtag"), "team").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains(r#""outcome":"claimed""#), "{body}");

    let (agent, agent_token) = seller(&state, "rankagent").await;
    saved(&state, &agent_token, &json!({ "kind": "agent" })).await;
    let (status, body) = claim(&state, &agent_token, &agent, &unique("agenttag"), "agent").await;
    assert!(!body.contains("is a team"), "{status}: {body}");
}
