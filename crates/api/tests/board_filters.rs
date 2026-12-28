// SPDX-License-Identifier: Apache-2.0
//! **Board filters: Operated, Automated, operated by, rate, start (spec 036).**
//!
//! The acceptance rows A1–A10 on real Postgres, each beside the control that proves it can fail,
//! over SC-001's fixture: twelve teams on one tag's Teams board with every combination the facets
//! read — the Operated badge worn, switched off and absent; automated agent members;
//! `operating_org` links in four spellings; floors either side of a band's bound; starts in hours,
//! days and weeks; a pause, an operator window and none. Beside them: the Agents board (US2), the
//! Humans board's refusals (FR-003), today's global board (FR-001), MCP's parity (FR-014) and a
//! 1,200-claim board for the bound (A7).
//!
//! A4's fixed-price half — a $29/h fixed-price team — waits for spec 037's list price, which does not
//! exist; the floor half is here. The canonical-key injectivity proof (A8's key half) is a unit
//! test beside the key builder (`board_filter.rs`); this file proves the API half: one filter in
//! any spelling is one response and one validator.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::too_many_lines,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::{
    body::Body,
    http::{HeaderMap, Request, StatusCode, header},
};
use ever_now_api::{AppState, plugins, router};
use ever_now_auth::{claim_handle, create_session, issue_login, verify_login};
use ever_now_core::{Currency, Money};
use ever_now_db::{PgPool, apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_auction::operator::{self, PushedWindow, StartRule};
use ever_now_plugin_auction::store;
use ever_now_plugin_host::{MoneyScope, apply};
use ever_now_plugin_ranks::{ClaimRequest, MANIFEST, RankPolicy, place_claim};
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use sqlx::Acquire as _;
use time::{Duration, OffsetDateTime};
use tower::ServiceExt as _;

// ── harness ─────────────────────────────────────────────────────────────────────────────────────

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — a public board's \
             filters are under test"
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

/// The marker the screen holds on: a link or a member carrying it is stored HELD (D85).
const HOLD: &str = "HOLDME";

/// Holds any submission carrying [`HOLD`] and passes the rest, so one link or one member of a save
/// can be held while everything else on the card publishes.
#[derive(Debug)]
struct HoldsMarked;

#[async_trait::async_trait]
impl ever_now_moderation_api::ModerationScreen for HoldsMarked {
    async fn screen(
        &self,
        request: &ever_now_moderation_api::ScreenRequest,
    ) -> ever_now_moderation_api::Verdict {
        if request.content.contains(HOLD) {
            ever_now_moderation_api::Verdict::Fail {
                categories: vec![ever_now_moderation_api::Category::FraudOrSpam],
            }
        } else {
            ever_now_moderation_api::Verdict::Pass
        }
    }
}

/// The launch posture, with a screen that passes everything not marked [`HOLD`].
async fn app_state() -> Option<AppState> {
    let mut state = AppState::new(Hub::new()).with_pool(pool().await?);
    state.require_auth = true;
    Some(state.with_screen(Some(Arc::new(HoldsMarked)), Some("test-policy".to_owned())))
}

/// A well-formed handle, slug or locale suffix (≤30 chars) no other run will draw.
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

/// Status, headers and the exact bytes.
async fn send_full(state: &AppState, request: Request<Body>) -> (StatusCode, HeaderMap, Vec<u8>) {
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("the router cannot fail");
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), 8 * 1024 * 1024)
        .await
        .expect("a response body");
    (status, headers, bytes.to_vec())
}

async fn send(state: &AppState, request: Request<Body>) -> (StatusCode, String) {
    let (status, _, bytes) = send_full(state, request).await;
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

async fn get(state: &AppState, uri: &str) -> (StatusCode, Value) {
    let (status, body) = send(state, build("GET", uri, None, None)).await;
    (status, serde_json::from_str(&body).unwrap_or(Value::Null))
}

/// A `200` board, or a failure naming what came back.
async fn board(state: &AppState, uri: &str) -> Value {
    let (status, body) = get(state, uri).await;
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    body
}

/// A refusal's sentence: the problem document's `detail`, or the body itself.
async fn refused(state: &AppState, uri: &str) -> (StatusCode, String) {
    let (status, body) = send(state, build("GET", uri, None, None)).await;
    let detail = serde_json::from_str::<Value>(&body)
        .ok()
        .and_then(|problem| problem["detail"].as_str().map(str::to_owned))
        .unwrap_or(body);
    (status, detail)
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

/// A rank claim on `(tag, locale, market)` for today, straight through the ranks plugin.
async fn claim(state: &AppState, seller: &str, tag: &str, locale: &str, market: &str, minor: i64) {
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
            market: market.to_owned(),
            amount: Money::from_minor(minor, Currency::Usd),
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

/// What a seller has on sale: nothing, an hour on the queue, or an hour in operator windows.
#[derive(Debug, Clone, Copy)]
enum Sale {
    Nothing,
    /// An hour at `floor`, starting `starts_in` from now, paused or not.
    Queue {
        floor: i64,
        starts_in: Duration,
        paused: bool,
    },
    /// An hour at `floor` on the operator-slot rule, with one window `at` from now, or none.
    Windows {
        floor: i64,
        at: Option<Duration>,
    },
}

/// Lists `sale` for `seller` through the auction plugin's own store.
async fn list(state: &AppState, seller: &str, sale: Sale) {
    if matches!(sale, Sale::Nothing) {
        return;
    }
    let pool = state.pool.as_ref().expect("a pool");
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let usd = |minor| Money::from_minor(minor, Currency::Usd);
    let now = OffsetDateTime::now_utc();
    match sale {
        Sale::Nothing => {}
        Sale::Queue {
            floor,
            starts_in,
            paused,
        } => {
            store::upsert_listing(
                &mut tx,
                seller,
                Duration::hours(1),
                usd(floor),
                Duration::ZERO,
                false,
            )
            .await
            .expect("listing");
            sqlx::query("UPDATE p_auction.listing SET queue_until = $2 WHERE seller = $1")
                .bind(seller)
                .bind(now + starts_in)
                .execute(&mut *tx)
                .await
                .expect("queue tail");
            store::set_paused(&mut tx, seller, paused)
                .await
                .expect("pause");
        }
        Sale::Windows { floor, at } => {
            store::upsert_listing(
                &mut tx,
                seller,
                Duration::hours(1),
                usd(floor),
                Duration::ZERO,
                false,
            )
            .await
            .expect("listing");
            store::set_start_rule(&mut tx, seller, StartRule::OperatorSlots)
                .await
                .expect("rule");
            if let Some(at) = at {
                let start = (now + at)
                    .replace_second(0)
                    .unwrap()
                    .replace_nanosecond(0)
                    .unwrap();
                store::lock_listing(&mut tx, seller).await.expect("lock");
                operator::replace(
                    &mut tx,
                    seller,
                    &[PushedWindow {
                        start_at: start,
                        end_at: start + Duration::hours(1),
                        capacity: 1,
                    }],
                    "console",
                    now,
                )
                .await
                .expect("a window");
            }
        }
    }
    tx.commit().await.expect("commit");
}

/// An Ever Ops link to a `kind` (an agent or a team), as a body carries it.
fn ever_ops_link(kind: &str) -> Value {
    json!({
        "instance_url": "https://ops-app.ever.co",
        "kind": kind,
        "ref": "0192f0a1-7c3e-7d2a-9b1e-0a1b2c3d4e5f",
        "provider_ref": "0192f0a1-7c3e-7d2a-9b1e-ffffffffffff",
    })
}

// ── SC-001's fixture: twelve teams ──────────────────────────────────────────────────────────────

/// An agent member: operated by a person, or automated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Agent {
    Operated,
    Automated,
}

/// One fixture team, in paid-rank order.
struct Team {
    label: &'static str,
    agents: &'static [Agent],
    /// The Operated badge and its Ever Ops link.
    ops: bool,
    hidden: &'static [&'static str],
    operating: Option<&'static str>,
    sale: Sale,
}

const fn queue(floor: i64, hours: i64, paused: bool) -> Sale {
    Sale::Queue {
        floor,
        starts_in: Duration::hours(hours),
        paused,
    }
}

/// The twelve, ranked 1..12 by what they paid. Every expected set below is spelled from this table.
const TEAMS: [Team; 12] = [
    Team {
        label: "op-now",
        agents: &[Agent::Operated],
        ops: true,
        hidden: &[],
        operating: Some("https://www.ever.tech/"),
        sale: queue(4_000, 3, false),
    },
    Team {
        label: "auto-soon",
        agents: &[Agent::Automated],
        ops: false,
        hidden: &[],
        operating: Some("https://other.example/"),
        sale: queue(5_000, 3, false),
    },
    Team {
        label: "op-hidden",
        agents: &[Agent::Operated],
        ops: true,
        hidden: &["ops"],
        operating: Some("https://www.ever.tech/"),
        sale: queue(1_900, 72, false),
    },
    Team {
        label: "op-paused",
        agents: &[Agent::Operated],
        ops: true,
        hidden: &[],
        operating: Some("https://ever.tech/about"),
        sale: queue(4_000, 3, true),
    },
    Team {
        label: "op-auto",
        agents: &[Agent::Operated, Agent::Automated],
        ops: true,
        hidden: &[],
        operating: None,
        sale: queue(12_000, 72, false),
    },
    Team {
        label: "op-unlisted",
        agents: &[Agent::Operated],
        ops: true,
        hidden: &[],
        operating: Some("https://www.ever.tech/"),
        sale: Sale::Nothing,
    },
    Team {
        label: "auto-far",
        agents: &[Agent::Automated],
        ops: true,
        hidden: &[],
        operating: Some("https://EVER.tech"),
        sale: queue(2_900, 240, false),
    },
    Team {
        label: "op-other",
        agents: &[Agent::Operated],
        ops: true,
        hidden: &[],
        operating: Some("https://other.example"),
        sale: queue(5_000, 0, false),
    },
    Team {
        label: "op-unlinked",
        agents: &[Agent::Operated],
        ops: false,
        hidden: &[],
        operating: None,
        sale: queue(2_500, 3, false),
    },
    Team {
        label: "op-window",
        agents: &[Agent::Operated],
        ops: true,
        hidden: &[],
        operating: Some("https://www.ever.tech"),
        sale: Sale::Windows {
            floor: 6_000,
            at: Some(Duration::hours(5)),
        },
    },
    Team {
        label: "op-no-window",
        agents: &[Agent::Operated],
        ops: true,
        hidden: &[],
        operating: None,
        sale: Sale::Windows {
            floor: 6_000,
            at: None,
        },
    },
    Team {
        label: "auto-hidden",
        agents: &[Agent::Automated],
        ops: false,
        hidden: &["automated"],
        operating: None,
        sale: queue(2_499, 23, false),
    },
];

/// The fixture as created: the tag, the locale its global-board twin is scoped to, and each team's
/// handle by label, in rank order.
struct Fixture {
    tag: String,
    locale: String,
    handles: Vec<(&'static str, String)>,
}

impl Fixture {
    fn handle(&self, label: &str) -> &str {
        &self
            .handles
            .iter()
            .find(|(name, _)| *name == label)
            .unwrap_or_else(|| panic!("no fixture team {label}"))
            .1
    }

    fn handles_of(&self, labels: &[&str]) -> BTreeSet<String> {
        labels
            .iter()
            .map(|label| self.handle(label).to_owned())
            .collect()
    }

    /// The tag board's URI for `query` on the Teams board.
    fn board(&self, query: &str) -> String {
        format!("/v1/tags/{}/board?market=team{query}", self.tag)
    }
}

/// Creates SC-001's twelve teams: each one's card, its listing, a claim on the fixture tag's Teams
/// board and the same claim in a locale nobody else uses, so today's global Teams board scoped to
/// it holds exactly these twelve.
async fn twelve_teams(state: &AppState) -> Fixture {
    let tag = unique("crews");
    let locale = format!("zz{}", unique("f").replace('-', ""));
    let mut handles = Vec::new();
    for (position, team) in (0_i64..).zip(TEAMS.iter()) {
        let (handle, token) = seller(state, "crew").await;
        let mut members = vec![json!({ "display_name": "Ana", "kind": "human", "is_lead": true })];
        for (index, agent) in team.agents.iter().enumerate() {
            members.push(json!({
                "display_name": format!("Agent {index}"),
                "kind": "agent",
                "operated": *agent == Agent::Operated,
            }));
        }
        let links: Vec<Value> = team
            .operating
            .iter()
            .map(|url| json!({ "kind": "operating_org", "url": url, "label": "Provider" }))
            .collect();
        let mut body = json!({
            "kind": "team",
            "display_name": team.label,
            "members": members,
            "links": links,
            "badges_hidden": team.hidden,
        });
        if team.ops {
            body["managed_by"] = json!("ever-ops");
            body["ever_ops_link"] = ever_ops_link("team");
        }
        save(state, &token, &body).await;
        list(state, &handle, team.sale).await;
        let minor = 3_000 - position * 100;
        claim(state, &handle, &tag, "", "team", minor).await;
        claim(state, &handle, &tag, &locale, "team", minor).await;
        handles.push((team.label, handle));
    }
    Fixture {
        tag,
        locale,
        handles,
    }
}

/// The handles a board's rows name, as a set.
fn handles(board: &Value, key: &str) -> BTreeSet<String> {
    board["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .map(|row| row[key].as_str().expect("a handle").to_owned())
        .collect()
}

/// `(handle, rank)` for every row, in the order sent.
fn ranks(board: &Value, key: &str) -> Vec<(String, i64)> {
    board["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .map(|row| {
            (
                row[key].as_str().expect("a handle").to_owned(),
                row["rank"].as_i64().expect("a rank"),
            )
        })
        .collect()
}

// ── A1, A2, A3, A4, A5, A6, A7 (matched): the facets on the Teams board ────────────────────────

/// **A1–A6 on SC-001's fixture.** Each facet narrows the Teams board to exactly the expected rows,
/// each keeping its unfiltered rank, with `filters` echoed and `population` counted.
///
/// Controls, row by row: A1 — the team with only automated agents is absent from `run=operated`
/// and on the unfiltered board; A2 — `run=operated` and the rendered Ops badge agree on all twelve, and the
/// team whose owner switched the Operated badge off is neither badged nor matched; A3 —
/// `operated_by=ever.tech` matches four spellings of the link and `evertech.example` matches none;
/// A4 — the $40 floor is in `25-50` and the $50 one is not (half-open); A5 — the paused team with
/// the same three-hour start is absent; A6 — the ranks are the unfiltered board's, and renumbering
/// them 1..n would not be.
#[tokio::test]
async fn each_facet_narrows_the_teams_board_and_every_row_keeps_its_rank() {
    let Some(state) = app_state().await else {
        return;
    };
    let fixture = twelve_teams(&state).await;
    let unfiltered = board(&state, &fixture.board("")).await;
    assert_eq!(unfiltered["totalClaims"], 12, "{unfiltered}");
    let all: Vec<(String, i64)> = ranks(&unfiltered, "handle");
    assert_eq!(
        all.iter().map(|(_, rank)| *rank).collect::<Vec<_>>(),
        (1..=12).collect::<Vec<_>>()
    );
    let rank_of = |handle: &str| all.iter().find(|(h, _)| h == handle).unwrap().1;

    // Every facet against the set spelled from `TEAMS`.
    let cases: [(&str, &[&str]); 12] = [
        (
            "&run=operated",
            &[
                "op-now",
                "op-paused",
                "op-auto",
                "op-unlisted",
                "op-other",
                "op-window",
                "op-no-window",
            ],
        ),
        (
            "&run=automated",
            &["auto-soon", "op-auto", "auto-far", "auto-hidden"],
        ),
        (
            "&operated_by=ever.tech",
            &[
                "op-now",
                "op-hidden",
                "op-paused",
                "op-unlisted",
                "auto-far",
                "op-window",
            ],
        ),
        ("&operated_by=evertech.example", &[]),
        ("&rate=lt25", &["op-hidden", "auto-hidden"]),
        (
            "&rate=25-50",
            &["op-now", "op-paused", "auto-far", "op-unlinked"],
        ),
        (
            "&rate=50-100",
            &["auto-soon", "op-other", "op-window", "op-no-window"],
        ),
        ("&rate=100-plus", &["op-auto"]),
        (
            "&starts=24h",
            &[
                "op-now",
                "auto-soon",
                "op-other",
                "op-unlinked",
                "op-window",
                "auto-hidden",
            ],
        ),
        (
            "&starts=7d",
            &[
                "op-now",
                "auto-soon",
                "op-hidden",
                "op-auto",
                "op-other",
                "op-unlinked",
                "op-window",
                "auto-hidden",
            ],
        ),
        (
            "&run=operated&starts=7d",
            &["op-now", "op-auto", "op-other", "op-window"],
        ),
        ("&run=automated&rate=50-100&starts=24h", &["auto-soon"]),
    ];
    for (query, expected) in cases {
        let filtered = board(&state, &fixture.board(query)).await;
        assert_eq!(
            handles(&filtered, "handle"),
            fixture.handles_of(expected),
            "{query}: {filtered}"
        );
        // A6: every row keeps the rank it holds unfiltered, and the rows stay in paid order.
        let kept = ranks(&filtered, "handle");
        for (handle, rank) in &kept {
            assert_eq!(*rank, rank_of(handle), "{query}: {handle} was renumbered");
        }
        assert!(
            kept.windows(2).all(|pair| pair[0].1 < pair[1].1),
            "{query}: paid order"
        );
        // A7 (matched): what matched within the pool, before the page.
        let matched = i64::try_from(expected.len()).unwrap();
        assert_eq!(
            filtered["population"],
            json!({ "bound": 1000, "searched": 12, "matched": matched }),
            "{query}"
        );
        assert!(filtered["filters"].is_object(), "{query}: {filtered}");
        // The whole board's count is the whole board's, filtered or not ("4 of 12").
        assert_eq!(filtered["totalClaims"], 12, "{query}");
    }

    // A1's control: the automated-only team is on the board, and not among the operated.
    let operated = board(&state, &fixture.board("&run=operated")).await;
    assert!(handles(&unfiltered, "handle").contains(fixture.handle("auto-soon")));
    assert!(!handles(&operated, "handle").contains(fixture.handle("auto-soon")));

    // A2: the filter and the rendered badge agree on every row of the fixture, including the
    // team whose owner switched the Operated badge off (badged nothing, matched nothing).
    let operated_set = handles(&operated, "handle");
    for row in unfiltered["entries"].as_array().unwrap() {
        let wears_ops = row["badges"]
            .as_array()
            .unwrap()
            .iter()
            .any(|badge| badge == "ops");
        let handle = row["handle"].as_str().unwrap();
        assert_eq!(
            wears_ops,
            operated_set.contains(handle),
            "A2 disagreement on {handle}: {row}"
        );
    }
    let hidden = unfiltered["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["handle"] == fixture.handle("op-hidden"))
        .unwrap();
    assert_eq!(
        hidden["badges"],
        json!(["team"]),
        "the switched-off Operated badge is not rendered"
    );
    assert!(!operated_set.contains(fixture.handle("op-hidden")));

    // A3: four spellings of the operator are one filter, echoed canonical.
    for spelling in [
        "ever.tech",
        "Ever.Tech",
        "www.ever.tech",
        "https%3A%2F%2Fwww.ever.tech%2F",
    ] {
        let by = board(&state, &fixture.board(&format!("&operated_by={spelling}"))).await;
        assert_eq!(
            by["filters"],
            json!({ "operated_by": "ever.tech" }),
            "{spelling}"
        );
        assert_eq!(
            handles(&by, "handle"),
            fixture.handles_of(&[
                "op-now",
                "op-hidden",
                "op-paused",
                "op-unlisted",
                "auto-far",
                "op-window"
            ]),
            "{spelling}"
        );
    }
    // A matching nothing is an empty board that says so, never a 404 (US1.3).
    let none = board(&state, &fixture.board("&operated_by=evertech.example")).await;
    assert_eq!(none["entries"], json!([]));
    assert_eq!(none["population"]["matched"], 0);

    // A4: $40 is in 25-50; $50 is in 50-100 and not 25-50; $25.00 is in 25-50 and $24.99 is not.
    let mid = handles(
        &board(&state, &fixture.board("&rate=25-50")).await,
        "handle",
    );
    assert!(mid.contains(fixture.handle("op-now")));
    assert!(!mid.contains(fixture.handle("op-other")));
    assert!(mid.contains(fixture.handle("op-unlinked")));
    assert!(!mid.contains(fixture.handle("auto-hidden")));

    // A5: the three-hour start is in; the paused team with the same commitment is not.
    let soon = handles(
        &board(&state, &fixture.board("&starts=24h")).await,
        "handle",
    );
    assert!(soon.contains(fixture.handle("op-now")));
    assert!(!soon.contains(fixture.handle("op-paused")));
    // ... and the pause is not a badge: the paused team is matched by every other facet.
    assert!(operated_set.contains(fixture.handle("op-paused")));
    assert!(mid.contains(fixture.handle("op-paused")));
    // A seller with nothing on sale: matched by run and operated_by, never by rate or starts.
    assert!(operated_set.contains(fixture.handle("op-unlisted")));
    let week = handles(&board(&state, &fixture.board("&starts=7d")).await, "handle");
    assert!(!week.contains(fixture.handle("op-unlisted")));
    // The operator window five hours out is a start; a listing with no window has none.
    assert!(soon.contains(fixture.handle("op-window")));
    assert!(!week.contains(fixture.handle("op-no-window")));

    // A6's control: the operated, starting-this-week teams hold ranks 1, 5, 8 and 10 — a board
    // that renumbered its filtered rows would say 1, 2, 3, 4, and the assertion above would fail.
    let narrowed = board(&state, &fixture.board("&run=operated&starts=7d")).await;
    let numbers: Vec<i64> = ranks(&narrowed, "handle")
        .into_iter()
        .map(|(_, rank)| rank)
        .collect();
    assert_eq!(numbers, [1, 5, 8, 10]);
    assert_ne!(numbers, (1..=4).collect::<Vec<_>>());

    // The other two orderings are views of the same narrowed pool: same rows, same ranks.
    for sort in ["hoursSold", "earned"] {
        let sorted = board(
            &state,
            &fixture.board(&format!("&run=operated&starts=7d&sort={sort}")),
        )
        .await;
        let mut same = ranks(&sorted, "handle");
        same.sort_by_key(|(_, rank)| *rank);
        assert_eq!(same, ranks(&narrowed, "handle"), "{sort}");
        assert_eq!(sorted["population"], narrowed["population"], "{sort}");
    }
    // A limit cuts the page, never the count.
    let page = board(&state, &fixture.board("&run=operated&starts=7d&limit=2")).await;
    assert_eq!(ranks(&page, "handle").len(), 2);
    assert_eq!(page["population"]["matched"], 4);
}

/// **FR-001 on today's global board.** The same filters narrow `/v1/boards/today`: the rows keep
/// their ranks, `total_rows` counts what the pages are cut from, and the board-wide `totals` stay
/// the board's. The control: the unfiltered board of the same coordinates has all twelve and
/// carries neither `filters` nor `population`.
#[tokio::test]
async fn todays_global_board_takes_the_same_filters() {
    let Some(state) = app_state().await else {
        return;
    };
    let fixture = twelve_teams(&state).await;
    let base = format!("/v1/boards/today?market=team&locale={}", fixture.locale);
    let unfiltered = board(&state, &base).await;
    assert_eq!(unfiltered["total_rows"], 12, "{unfiltered}");
    assert!(unfiltered.get("filters").is_none() && unfiltered.get("population").is_none());

    let narrowed = board(&state, &format!("{base}&run=operated&starts=7d")).await;
    assert_eq!(
        handles(&narrowed, "seller"),
        fixture.handles_of(&["op-now", "op-auto", "op-other", "op-window"])
    );
    let numbers: Vec<i64> = ranks(&narrowed, "seller")
        .into_iter()
        .map(|(_, rank)| rank)
        .collect();
    assert_eq!(numbers, [1, 5, 8, 10], "{narrowed}");
    assert_eq!(narrowed["total_rows"], 4);
    assert_eq!(
        narrowed["population"],
        json!({ "bound": 1000, "searched": 12, "matched": 4 })
    );
    assert_eq!(
        narrowed["filters"],
        json!({ "run": "operated", "starts": "7d" })
    );
    assert_eq!(
        narrowed["totals"], unfiltered["totals"],
        "the board's totals are the board's"
    );
    // Paged like any global board: two per page, the second page holds ranks 8 and 10.
    let second = board(
        &state,
        &format!("{base}&run=operated&starts=7d&per_page=2&page=2"),
    )
    .await;
    let numbers: Vec<i64> = ranks(&second, "seller")
        .into_iter()
        .map(|(_, rank)| rank)
        .collect();
    assert_eq!(numbers, [8, 10]);
    // A facet that can never match on a segment is refused here too.
    let (status, sentence) = refused(&state, "/v1/boards/today?market=human&run=operated").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        sentence.starts_with("this filter does not apply to people"),
        "{sentence}"
    );
    // The all-time board and a day's board take no filter (OP-036-3), and a
    // filter given there is refused rather than silently ignored — whatever its value. The controls:
    // an empty filter value is no filter, and a parameter that is not a filter is ignored as ever.
    let day = OffsetDateTime::now_utc().date();
    for board_uri in [
        format!("/v1/boards/all?market=team&locale={}", fixture.locale),
        format!("/v1/boards/{day}?market=team&locale={}", fixture.locale),
    ] {
        for filter in [
            "&run=operated",
            "&run=bogus",
            "&billing=team_rate",
            "&starts=7d",
        ] {
            let (status, sentence) = refused(&state, &format!("{board_uri}{filter}")).await;
            assert_eq!(
                status,
                StatusCode::UNPROCESSABLE_ENTITY,
                "{board_uri}{filter}"
            );
            assert!(
                sentence.starts_with("filters are offered on today's board and tag boards only"),
                "{board_uri}{filter}: {sentence}"
            );
        }
        for harmless in ["", "&run=", "&colour=red"] {
            let (status, body) = get(&state, &format!("{board_uri}{harmless}")).await;
            assert_eq!(status, StatusCode::OK, "{board_uri}{harmless}: {body}");
        }
    }
}

// ── US2: the Agents board, and the Humans board's refusals ─────────────────────────────────────

/// **US2.1 + A2 on agents.** `run=automated` lists exactly the agents wearing Automated and
/// `run=operated` exactly those wearing the Operated badge. The controls are the two owners who
/// switched their badge off: an operated agent with `badges_hidden = ['ops']` and an automated one
/// with `['automated']` wear nothing past the kind and match nothing.
///
/// **US2.3 + FR-003.** On the Humans board `run` and `operated_by` are refused with a sentence, and
/// `billing` is refused on every board; `rate` and `starts` apply to people (the control).
#[tokio::test]
async fn the_agents_board_filters_on_the_badges_it_renders_and_people_are_not_run() {
    let Some(state) = app_state().await else {
        return;
    };
    let tag = unique("bots");
    let agents: [(&str, Value); 4] = [
        ("automated", json!({ "kind": "agent", "automated": true })),
        (
            "automated-hidden",
            json!({ "kind": "agent", "automated": true, "badges_hidden": ["automated"] }),
        ),
        (
            "operated",
            json!({ "kind": "agent", "managed_by": "ever-ops", "ever_ops_link": ever_ops_link("agent"), "automated": false }),
        ),
        (
            "operated-hidden",
            json!({ "kind": "agent", "managed_by": "ever-ops", "ever_ops_link": ever_ops_link("agent"), "automated": false, "badges_hidden": ["ops"] }),
        ),
    ];
    let mut handles_by = Vec::new();
    for (position, (label, mut body)) in (0_i64..).zip(agents) {
        let (handle, token) = seller(&state, "bot").await;
        body["display_name"] = json!(label);
        save(&state, &token, &body).await;
        claim(&state, &handle, &tag, "", "agent", 2_000 - position * 100).await;
        handles_by.push((label, handle));
    }
    let handle = |label: &str| {
        handles_by
            .iter()
            .find(|(name, _)| *name == label)
            .unwrap()
            .1
            .clone()
    };
    let uri = |query: &str| format!("/v1/tags/{tag}/board?market=agent{query}");
    let unfiltered = board(&state, &uri("")).await;
    let automated = handles(&board(&state, &uri("&run=automated")).await, "handle");
    let operated = handles(&board(&state, &uri("&run=operated")).await, "handle");
    assert_eq!(automated, BTreeSet::from([handle("automated")]));
    assert_eq!(operated, BTreeSet::from([handle("operated")]));
    // A2: one derivation — every row's badge and its filter agree, the switched-off two included.
    for row in unfiltered["entries"].as_array().unwrap() {
        let badges: Vec<&str> = row["badges"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let name = row["handle"].as_str().unwrap();
        assert_eq!(badges.contains(&"ops"), operated.contains(name), "{row}");
        assert_eq!(
            badges.contains(&"automated"),
            automated.contains(name),
            "{row}"
        );
    }

    // The Humans board: run and operated_by refused, rate and starts offered.
    let person_tag = unique("people");
    let (person, _) = seller(&state, "person").await;
    claim(&state, &person, &person_tag, "", "human", 900).await;
    list(&state, &person, queue(1_900, 1, false)).await;
    for query in ["&run=operated", "&operated_by=ever.tech"] {
        let (status, sentence) = refused(
            &state,
            &format!("/v1/tags/{person_tag}/board?market=human{query}"),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{query}");
        assert!(
            sentence.starts_with("this filter does not apply to people"),
            "{query}: {sentence}"
        );
    }
    let people = board(
        &state,
        &format!("/v1/tags/{person_tag}/board?market=human&rate=lt25&starts=24h"),
    )
    .await;
    assert_eq!(handles(&people, "handle"), BTreeSet::from([person.clone()]));
    // `billing` waits for spec 037 on every market, Teams included (US1.4).
    for market in ["human", "agent", "team"] {
        let (status, sentence) = refused(
            &state,
            &format!("/v1/tags/{person_tag}/board?market={market}&billing=team_rate"),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{market}");
        assert!(
            sentence.starts_with("billing mode is not available yet"),
            "{market}: {sentence}"
        );
    }
}

// ── A7: the bound ───────────────────────────────────────────────────────────────────────────────

/// **A7 / US3.1.** On a board of 1,200 claims a filter searches the top 1,000 by paid rank and
/// says so: `{bound: 1000, searched: 1000, matched: n}`, `n` counting the matches inside the pool
/// only. The control: a seller at rank 1,100 matches the facet and is NOT returned — the bound is
/// real, not a label — while the unfiltered board still counts all 1,200.
#[tokio::test]
async fn a_filter_searches_the_top_thousand_and_says_so() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool");
    let tag = unique("crowd");
    let prefix = unique("bulk");
    let today = OffsetDateTime::now_utc().date();
    // 1,200 claims straight into the ranks plugin's table: rank g pays 1,000,000 - g.
    sqlx::query(
        "INSERT INTO p_ranks.claim (seller, tag, locale, market, day, amount_minor, currency)
         SELECT $1 || '-' || g, $2, '', 'team', $3, 1000000 - g, 'USD'
           FROM generate_series(1, 1200) AS g",
    )
    .bind(&prefix)
    .bind(&tag)
    .bind(today)
    .execute(pool)
    .await
    .expect("the crowd");
    for rank in [10, 500, 1_100] {
        list(&state, &format!("{prefix}-{rank}"), queue(1_900, 1, false)).await;
    }

    let uri = format!("/v1/tags/{tag}/board?market=team&rate=lt25&limit=100");
    let filtered = board(&state, &uri).await;
    assert_eq!(
        filtered["population"],
        json!({ "bound": 1000, "searched": 1000, "matched": 2 }),
        "{}",
        filtered["population"]
    );
    let numbers: Vec<i64> = ranks(&filtered, "handle")
        .into_iter()
        .map(|(_, rank)| rank)
        .collect();
    assert_eq!(
        numbers,
        [10, 500],
        "rank 1,100 matches and is outside the bound"
    );
    let unfiltered = board(&state, &format!("/v1/tags/{tag}/board?market=team&limit=1")).await;
    assert_eq!(unfiltered["totalClaims"], 1200);
    assert_eq!(filtered["totalClaims"], 1200);
}

// ── A8, A9, A10: one key, refused before reading, and no difference without a filter ───────────

/// **A8 / US3.2, the API half.** The same filters in another order and case are one canonical
/// filter: byte-identical bodies and one `ETag`, so any cache keyed on the response or its
/// validator holds one entry. The control: dropping one facet is a different body and a different
/// `ETag`.
#[tokio::test]
async fn the_same_filters_in_any_spelling_are_one_answer() {
    let Some(state) = app_state().await else {
        return;
    };
    let fixture = twelve_teams(&state).await;
    let fetch = |uri: String| {
        let state = state.clone();
        async move {
            let (status, headers, bytes) = send_full(&state, build("GET", &uri, None, None)).await;
            assert_eq!(status, StatusCode::OK, "{uri}");
            (headers.get(header::ETAG).cloned().expect("an ETag"), bytes)
        }
    };
    let (tag_a, bytes_a) =
        fetch(fixture.board("&run=operated&operated_by=ever.tech&starts=7d")).await;
    let (tag_b, bytes_b) = fetch(format!(
        "/v1/tags/{}/board?starts=7D&operated_by=WWW.Ever.Tech&market=team&run=Operated",
        fixture.tag
    ))
    .await;
    assert_eq!(bytes_a, bytes_b, "one filter, one body");
    assert_eq!(tag_a, tag_b, "one filter, one validator");
    let (tag_c, bytes_c) = fetch(fixture.board("&run=operated&starts=7d")).await;
    assert_ne!(bytes_a, bytes_c, "a dropped facet is a different answer");
    assert_ne!(tag_a, tag_c);
}

/// **A9 / US3.3.** An out-of-vocabulary value, an over-long one and a repeated parameter are each
/// `422` with a sentence naming the parameter and its form — on a deployment with NO database, so
/// the `422` is proof that nothing was read. The controls: the same request with a valid value on
/// that deployment reaches for the database (`503`), and on a real one is `200`.
#[tokio::test]
async fn a_bad_filter_is_refused_before_anything_is_read() {
    let Some(state) = app_state().await else {
        return;
    };
    let fixture = twelve_teams(&state).await;
    let mut cold = AppState::new(Hub::new());
    cold.require_auth = true;
    let long = format!("&operated_by={}.tech", "e".repeat(300));
    let cases = [
        (
            "&rate=25-49",
            "`rate` must be lt25, 25-50, 50-100 or 100-plus",
        ),
        ("&run=robots", "`run` must be operated or automated"),
        ("&starts=1w", "`starts` must be 24h or 7d"),
        (
            "&billing=hourly",
            "`billing` must be per_member or team_rate",
        ),
        (
            long.as_str(),
            "`operated_by` must be a host such as ever.tech or a link to one",
        ),
        (
            "&run=operated&run=automated",
            "`run` was given more than once",
        ),
    ];
    for (query, sentence) in cases {
        for (deployment, which) in [(&cold, "no database"), (&state, "a database")] {
            let (status, detail) = refused(deployment, &fixture.board(query)).await;
            assert_eq!(
                status,
                StatusCode::UNPROCESSABLE_ENTITY,
                "{which}: {query}: {detail}"
            );
            assert!(detail.contains(sentence), "{which}: {query}: {detail}");
        }
    }
    let (status, _) = refused(&cold, &fixture.board("&run=operated")).await;
    assert_eq!(
        status,
        StatusCode::SERVICE_UNAVAILABLE,
        "a valid filter goes on to read"
    );
    let (status, _) = refused(&cold, "/v1/boards/today?market=team&rate=nope").await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "today's board refuses first too"
    );
    board(&state, &fixture.board("&run=operated")).await;

    // FR-003's market refusals and the closed boards' refusal are made before
    // any read too — on the deployment with no database, each is its `422` and never a `503`.
    let tag = &fixture.tag;
    for (uri, sentence) in [
        (
            format!("/v1/tags/{tag}/board?market=human&run=operated"),
            "this filter does not apply to people",
        ),
        (
            format!("/v1/tags/{tag}/board?market=human&operated_by=ever.tech"),
            "this filter does not apply to people",
        ),
        (
            format!("/v1/tags/{tag}/board?market=team&billing=team_rate"),
            "billing mode is not available yet",
        ),
        (
            "/v1/boards/today?market=human&run=operated".to_owned(),
            "this filter does not apply to people",
        ),
        (
            "/v1/boards/today?market=team&billing=per_member".to_owned(),
            "billing mode is not available yet",
        ),
        (
            "/v1/boards/all?market=team&rate=lt25".to_owned(),
            "filters are offered on today's board and tag boards only",
        ),
        (
            "/v1/boards/2026-01-02?market=team&run=operated".to_owned(),
            "filters are offered on today's board and tag boards only",
        ),
    ] {
        let (status, detail) = refused(&cold, &uri).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{uri}: {detail}");
        assert!(detail.contains(sentence), "{uri}: {detail}");
    }
    // ... and MCP's: a bad argument and a person's `run` are the route's sentences, with no read.
    for (arguments, sentence) in [
        (
            json!({ "tag": tag, "market": "team", "rate": "25-49" }),
            "`rate` must be",
        ),
        (
            json!({ "tag": tag, "market": "human", "run": "operated" }),
            "this filter does not apply to people",
        ),
        (
            json!({ "tag": tag, "market": "team", "billing": "team_rate" }),
            "billing mode is not available yet",
        ),
    ] {
        let (failed, text) = mcp_ranking(&cold, arguments.clone()).await;
        assert!(failed, "{arguments}");
        let text = text.as_str().unwrap_or_default();
        assert!(
            text.contains("422") && text.contains(sentence),
            "{arguments}: {text}"
        );
    }
    // The control for MCP: a valid filter there goes on to read, and is the `503` of no database.
    let (failed, text) = mcp_ranking(
        &cold,
        json!({ "tag": tag, "market": "team", "run": "operated" }),
    )
    .await;
    assert!(
        failed && text.as_str().unwrap_or_default().contains("503"),
        "{text}"
    );
}

/// The top-level keys of a JSON object, in the order its bytes carry them.
fn top_level_keys(bytes: &[u8]) -> Vec<String> {
    struct Keys(Vec<String>);
    impl<'de> serde::Deserialize<'de> for Keys {
        fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct Visit;
            impl<'de> serde::de::Visitor<'de> for Visit {
                type Value = Keys;
                fn expecting(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                    formatter.write_str("an object")
                }
                fn visit_map<A: serde::de::MapAccess<'de>>(
                    self,
                    mut map: A,
                ) -> Result<Keys, A::Error> {
                    let mut keys = Vec::new();
                    while let Some((key, _)) = map.next_entry::<String, serde::de::IgnoredAny>()? {
                        keys.push(key);
                    }
                    Ok(Keys(keys))
                }
            }
            deserializer.deserialize_map(Visit)
        }
    }
    serde_json::from_slice::<Keys>(bytes).expect("an object").0
}

/// **A10 / FR-004 / SC-003.** With no filter, both boards answer the bytes they answered before
/// filters existed, pinned to the pre-filter shape: the tag board's struct, field for field and
/// ending at `totalClaims`; today's board's nine keys in the order its `json!` always wrote them,
/// and its `totals` exactly. An empty value is no filter, so `?run=&rate=` is byte-identical to no
/// parameter at all, `ETag` included.
///
/// The controls run product code: a filter that keeps exactly the same rows
/// (`run=operated` with a page of one, whose one row is the operated #1) answers the unfiltered
/// bytes with `filters` and `population` added and NOTHING else changed — so the comparison above
/// is one that sees two added keys, and the empty-value request really took the unfiltered path.
#[tokio::test]
async fn an_unfiltered_board_is_byte_identical_to_the_baseline() {
    let Some(state) = app_state().await else {
        return;
    };
    let fixture = twelve_teams(&state).await;
    let today = format!("/v1/boards/today?market=team&locale={}", fixture.locale);
    let fetch = |uri: String| {
        let state = state.clone();
        async move {
            let (status, headers, bytes) = send_full(&state, build("GET", &uri, None, None)).await;
            assert_eq!(status, StatusCode::OK, "{uri}");
            (headers.get(header::ETAG).cloned(), bytes)
        }
    };
    for (bare, empty) in [
        (
            fixture.board(""),
            fixture.board("&run=&operated_by=&rate=&starts=&billing="),
        ),
        (
            fixture.board("&sort=earned"),
            fixture.board("&sort=earned&run="),
        ),
        (today.clone(), format!("{today}&run=&starts=")),
    ] {
        let (etag, baseline) = fetch(bare.clone()).await;
        let (empty_etag, same) = fetch(empty.clone()).await;
        assert_eq!(baseline, same, "{empty} is not byte-identical to {bare}");
        assert_eq!(etag, empty_etag);
        let keys = top_level_keys(&baseline);
        assert!(
            !keys
                .iter()
                .any(|key| key == "filters" || key == "population"),
            "{bare}: {keys:?}"
        );
    }

    // The tag board's shape is the pre-filter struct's, field for field, ending where it ended.
    let (_, bytes) = fetch(fixture.board("")).await;
    assert_eq!(
        top_level_keys(&bytes),
        ["tag", "market", "sort", "entries", "totalClaims"]
    );
    let text = String::from_utf8(bytes).unwrap();
    assert!(
        text.starts_with(&format!(
            "{{\"tag\":\"{}\",\"market\":\"team\",\"sort\":\"paidRank\",\"entries\":[",
            fixture.tag
        )),
        "{text}"
    );
    assert!(text.ends_with(",\"totalClaims\":12}"), "{text}");

    // Today's board: the nine keys `board_for_day`'s `json!` wrote before filters, in the order
    // its map serialises them, and the scoped board's totals exactly — twelve claims paying 3,000
    // down to 1,900, and no earned section on a locale-scoped board.
    let (_, bytes) = fetch(today.clone()).await;
    assert_eq!(
        top_level_keys(&bytes),
        [
            "entries",
            "locale",
            "market",
            "page",
            "per_page",
            "scope",
            "sort",
            "total_rows",
            "totals"
        ]
    );
    let text = String::from_utf8(bytes).unwrap();
    let day = OffsetDateTime::now_utc().date();
    assert!(text.starts_with("{\"entries\":[{"), "{text}");
    assert!(
        text.ends_with(&format!(
            "],\"locale\":\"{}\",\"market\":\"team\",\"page\":1,\"per_page\":25,\"scope\":\"{day}\",\
             \"sort\":\"paidRank\",\"total_rows\":12,\"totals\":{{\"claims\":12,\
             \"earned_minor\":0,\"paid_minor\":29400}}}}",
            fixture.locale
        )),
        "{text}"
    );

    // The controls. On the tag board, a filter that keeps the same single row adds exactly
    // `filters` and `population` after `totalClaims`, byte for byte.
    let (_, one) = fetch(fixture.board("&limit=1")).await;
    let (_, filtered) = fetch(fixture.board("&run=operated&limit=1")).await;
    assert_ne!(one, filtered, "a set filter is a different answer");
    let mut expected = one[..one.len() - 1].to_vec();
    expected.extend_from_slice(
        b",\"filters\":{\"run\":\"operated\"},\"population\":{\"bound\":1000,\"searched\":12,\"matched\":7}}",
    );
    assert_eq!(
        String::from_utf8(filtered).unwrap(),
        String::from_utf8(expected).unwrap()
    );
    // On today's board the same filter adds the two keys and counts its pages from what matched;
    // with those three set back, the bodies are equal.
    let (_, one) = fetch(format!("{today}&per_page=1")).await;
    let (_, filtered) = fetch(format!("{today}&per_page=1&run=operated")).await;
    assert_ne!(one, filtered);
    let mut filtered: Value = serde_json::from_slice(&filtered).unwrap();
    let object = filtered.as_object_mut().unwrap();
    assert_eq!(object.remove("filters"), Some(json!({ "run": "operated" })));
    assert_eq!(
        object.remove("population"),
        Some(json!({ "bound": 1000, "searched": 12, "matched": 7 }))
    );
    assert_eq!(
        object.insert("total_rows".to_owned(), json!(12)),
        Some(json!(7))
    );
    assert_eq!(filtered, serde_json::from_slice::<Value>(&one).unwrap());
}

// ── The publication gates, the operator host's spellings, a deactivated seller ───

/// A team's card: a lead, then `agents` (each `(display name, operated)`, `None` for "not said"),
/// the Operated badge when `ops`, and `links` as `operating_org` URLs in card order.
fn team_card(label: &str, agents: &[(&str, Option<bool>)], ops: bool, links: &[&str]) -> Value {
    let mut members = vec![json!({ "display_name": "Ana", "kind": "human", "is_lead": true })];
    for (name, operated) in agents {
        let mut member = json!({ "display_name": name, "kind": "agent" });
        if let Some(operated) = operated {
            member["operated"] = json!(operated);
        }
        members.push(member);
    }
    let links: Vec<Value> = links
        .iter()
        .map(|url| json!({ "kind": "operating_org", "url": url }))
        .collect();
    let mut body = json!({
        "kind": "team",
        "display_name": label,
        "members": members,
        "links": links,
    });
    if ops {
        body["managed_by"] = json!("ever-ops");
        body["ever_ops_link"] = ever_ops_link("team");
    }
    body
}

/// What the facets read is what a buyer can see, and nothing more.
///
/// - A HELD `operating_org` link names no operator: its host matches nothing, and the same host on a
///   published link does (the control). The leaky direction: a held destination selectable on a
///   public board.
/// - Of two `operating_org` links the first by position is the one "operated by" names, and the
///   only one the filter matches; the second matches nothing.
/// - A HELD automated member, and one that never said whether it is operated, make no team
///   `automated`; a published automated member does. A HELD operated member earns no Operated badge
///   and no `run=operated`; a published one does.
/// - A 300-character link (a card's whole limit) and a link to `ever.tech.` are `ever.tech` to the
///   filter, typed as a host or pasted whole, and the card's line names the same host.
/// - A deactivated seller matches neither `rate` nor `starts` — its market read lists nothing — and
///   still matches `run` (the control: deactivation is not a badge), and matched both before.
///
/// Each gate in `profiles::matching` (the three `published_at IS NOT NULL` and the `DISTINCT ON`)
/// turns this test red when removed.
#[tokio::test]
async fn the_publication_gates_hold_on_every_facet() {
    let Some(state) = app_state().await else {
        return;
    };
    let tag = unique("gates");
    let long_link = format!("https://www.ever.tech/{}", "p".repeat(278));
    let held_link = format!("https://held.example/{HOLD}");
    let held_automated = format!("{HOLD} Sweep");
    let held_operated = format!("{HOLD} Triage");
    let fixtures: Vec<(&str, Value, Sale)> = vec![
        (
            "held-link",
            team_card("held-link", &[("Triage", Some(true))], true, &[&held_link]),
            Sale::Nothing,
        ),
        (
            "open-link",
            team_card("open-link", &[], false, &["https://held.example/"]),
            Sale::Nothing,
        ),
        (
            "two-links",
            team_card(
                "two-links",
                &[],
                false,
                &["https://first.example/", "https://second.example/"],
            ),
            Sale::Nothing,
        ),
        (
            "held-auto",
            team_card("held-auto", &[(&held_automated, Some(false))], false, &[]),
            Sale::Nothing,
        ),
        (
            "unsaid-auto",
            team_card("unsaid-auto", &[("Sweep", None)], false, &[]),
            Sale::Nothing,
        ),
        (
            "open-auto",
            team_card("open-auto", &[("Sweep", Some(false))], false, &[]),
            Sale::Nothing,
        ),
        (
            "held-op",
            team_card("held-op", &[(&held_operated, Some(true))], true, &[]),
            Sale::Nothing,
        ),
        (
            "open-op",
            team_card("open-op", &[("Triage", Some(true))], true, &[]),
            Sale::Nothing,
        ),
        (
            "long-link",
            team_card("long-link", &[], false, &[&long_link]),
            Sale::Nothing,
        ),
        (
            "dotted-link",
            team_card("dotted-link", &[], false, &["https://ever.tech./"]),
            Sale::Nothing,
        ),
        (
            "gone",
            team_card("gone", &[("Triage", Some(true))], true, &[]),
            queue(4_000, 3, false),
        ),
    ];
    let mut handles_by: Vec<(&str, String)> = Vec::new();
    for (position, (label, body, sale)) in (0_i64..).zip(fixtures) {
        let (handle, token) = seller(&state, "gate").await;
        save(&state, &token, &body).await;
        list(&state, &handle, sale).await;
        claim(&state, &handle, &tag, "", "team", 3_000 - position * 100).await;
        handles_by.push((label, handle));
    }
    let handle = |label: &str| {
        handles_by
            .iter()
            .find(|(name, _)| *name == label)
            .unwrap()
            .1
            .clone()
    };
    let uri = |query: &str| format!("/v1/tags/{tag}/board?market=team{query}");
    let matched = |board: &Value| handles(board, "handle");
    let unfiltered = board(&state, &uri("")).await;
    let row = |label: &str| {
        unfiltered["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["handle"] == handle(label))
            .cloned()
            .unwrap()
    };

    // A held link names no operator — on the card or to the filter; a published one does.
    assert_eq!(row("held-link")["operatedBy"], Value::Null);
    let by_held = matched(&board(&state, &uri("&operated_by=held.example")).await);
    assert_eq!(by_held, BTreeSet::from([handle("open-link")]));

    // The first operating_org link by position is the operator; the second is nobody's.
    assert_eq!(row("two-links")["operatedBy"]["name"], "first.example");
    let first = matched(&board(&state, &uri("&operated_by=first.example")).await);
    assert_eq!(first, BTreeSet::from([handle("two-links")]));
    let second = matched(&board(&state, &uri("&operated_by=second.example")).await);
    assert!(second.is_empty(), "{second:?}");

    // Held and unsaid automated members make no team automated; a published one does.
    let automated = matched(&board(&state, &uri("&run=automated")).await);
    assert!(automated.contains(&handle("open-auto")));
    assert!(
        !automated.contains(&handle("held-auto")),
        "a held member said it"
    );
    assert!(
        !automated.contains(&handle("unsaid-auto")),
        "an unsaid member said it"
    );

    // A held operated member earns neither the Operated badge nor `run=operated`; a published one
    // both.
    let operated = matched(&board(&state, &uri("&run=operated")).await);
    assert!(operated.contains(&handle("open-op")));
    assert_eq!(row("open-op")["badges"], json!(["team", "ops"]));
    assert!(
        !operated.contains(&handle("held-op")),
        "a held member earned the Operated badge"
    );
    assert_eq!(row("held-op")["badges"], json!(["team"]));

    // A card's longest link and a trailing dot are `ever.tech`, however the filter is spelled.
    assert_eq!(row("long-link")["operatedBy"]["name"], "www.ever.tech");
    assert_eq!(row("dotted-link")["operatedBy"]["name"], "ever.tech");
    let both = BTreeSet::from([handle("long-link"), handle("dotted-link")]);
    let pasted = long_link.replace(':', "%3A").replace('/', "%2F");
    for spelling in [
        "ever.tech",
        "ever.tech.",
        "https%3A%2F%2Fever.tech.%2F",
        pasted.as_str(),
    ] {
        let by = board(&state, &uri(&format!("&operated_by={spelling}"))).await;
        assert_eq!(matched(&by), both, "{spelling}");
        assert_eq!(
            by["filters"],
            json!({ "operated_by": "ever.tech" }),
            "{spelling}"
        );
    }

    // A deactivated seller lists nothing, so neither market facet matches it; `run` still does.
    for query in ["&rate=25-50", "&starts=24h", "&run=operated"] {
        assert!(
            matched(&board(&state, &uri(query)).await).contains(&handle("gone")),
            "{query}: before"
        );
    }
    sqlx::query("UPDATE account SET deactivated_at = now() WHERE handle = $1")
        .bind(handle("gone"))
        .execute(state.pool.as_ref().unwrap())
        .await
        .expect("deactivate");
    for query in ["&rate=25-50", "&starts=24h"] {
        assert!(
            !matched(&board(&state, &uri(query)).await).contains(&handle("gone")),
            "{query}: a deactivated seller matched"
        );
    }
    assert!(matched(&board(&state, &uri("&run=operated")).await).contains(&handle("gone")));
}

// ── FR-014: MCP parity ──────────────────────────────────────────────────────────────────────────

/// One `get_tag_ranking` call, unwrapped: `(isError, structured data or text)`.
async fn mcp_ranking(state: &AppState, arguments: Value) -> (bool, Value) {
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
                "params": { "name": "get_tag_ranking", "arguments": arguments },
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let reply: Value = serde_json::from_str(&body).expect("json");
    let result = &reply["result"];
    let failed = result["isError"] == true;
    let payload = if failed {
        result["content"][0]["text"].clone()
    } else {
        result["structuredContent"]["data"].clone()
    };
    (failed, payload)
}

/// **FR-014.** `get_tag_ranking` takes the same five arguments with the same vocabularies, and
/// answers with the REST board's rows, `filters` and `population`. The controls: an argument out of
/// its vocabulary is a tool error carrying the route's 422 sentence, a person is not run, and the
/// tool's input schema lists the five with the route's vocabularies.
#[tokio::test]
async fn mcp_reads_the_same_filtered_board() {
    let Some(state) = app_state().await else {
        return;
    };
    let fixture = twelve_teams(&state).await;
    let rest = board(&state, &fixture.board("&run=operated&starts=7d")).await;
    let (failed, data) = mcp_ranking(
        &state,
        json!({ "tag": fixture.tag, "market": "team", "run": "operated", "starts": "7d", "rate": null }),
    )
    .await;
    assert!(!failed, "{data}");
    assert_eq!(data["filters"], rest["filters"]);
    assert_eq!(data["population"], rest["population"]);
    assert_eq!(ranks(&data, "handle"), ranks(&rest, "handle"));

    let (failed, text) = mcp_ranking(
        &state,
        json!({ "tag": fixture.tag, "market": "team", "rate": 25 }),
    )
    .await;
    assert!(failed);
    assert!(
        text.as_str().unwrap().contains("422") && text.as_str().unwrap().contains("`rate` must be"),
        "{text}"
    );
    let (failed, text) = mcp_ranking(
        &state,
        json!({ "tag": fixture.tag, "market": "human", "run": "operated" }),
    )
    .await;
    assert!(failed);
    assert!(
        text.as_str()
            .unwrap()
            .contains("this filter does not apply to people"),
        "{text}"
    );

    let (status, body) = send(
        &state,
        build(
            "POST",
            "/mcp",
            None,
            Some(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let tools: Value = serde_json::from_str(&body).unwrap();
    let ranking = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "get_tag_ranking")
        .unwrap();
    let properties = &ranking["inputSchema"]["properties"];
    assert_eq!(
        properties["rate"]["enum"],
        json!(["lt25", "25-50", "50-100", "100-plus"])
    );
    assert_eq!(properties["run"]["enum"], json!(["operated", "automated"]));
    assert_eq!(properties["starts"]["enum"], json!(["24h", "7d"]));
    assert_eq!(
        properties["billing"]["enum"],
        json!(["per_member", "team_rate"])
    );
    assert_eq!(properties["operated_by"]["maxLength"], 300);
}
