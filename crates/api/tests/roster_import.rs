// SPDX-License-Identifier: Apache-2.0
//! The roster import (spec 045): `ever_now_api::roster::run::import` against real Postgres.
//!
//! Every absence assertion carries its known-good control (constitution VII):
//!
//! - "a second run changes nothing" is a row diff over everything the import can write — and a
//!   third run with one changed line must move exactly that, or the diff proves nothing.
//! - "a dry run writes nothing" is the same diff, with the real run after it as the control.
//! - "the owner's acceptance is not recorded" is read from the row, and the owner's own accept —
//!   refused without the terms, then given — is what does record it.
//! - "a row is skipped" means nothing unless its neighbours in the same run were written.
//!
//! These require Postgres and skip without `DATABASE_URL`, like every integration test here.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::too_many_lines,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use core::future::Future;
use core::pin::Pin;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use ever_now_api::roster::run::{self, ImageSource, Options, Step};
use ever_now_api::roster::{DEFAULT_AVATAR_HOSTS, Roster};
use ever_now_api::{AppState, plugins, router};
use ever_now_db::{PgPool, apply as apply_migrations, connect};
use ever_now_moderation_api::{Verdict, fake::FixedScreen};
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use sqlx::{Acquire as _, Row as _};
use time::OffsetDateTime;
use tower::ServiceExt as _;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x00\x01";
const OTHER_PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x00\x02";

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — what an import \
             writes for a provider must not be skipped silently"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 8).await.expect("unreachable database");
    for set in plugins::migration_sets() {
        apply_migrations(&pool, &set).await.expect("migrations");
    }
    Some(pool)
}

fn unique(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() % 1_000_000_000)
        .unwrap_or_default();
    format!("{label}{nanos}x{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// A state with a screen that passes and a filesystem store of its own.
async fn app_state() -> Option<AppState> {
    let root = std::env::temp_dir().join(unique("ever-now-roster-fs-"));
    let store = ever_now_plugin_storage_fs::FsStore::new(&root).expect("a filesystem store");
    // The fake rail, as the launch posture has a rail: `--resume` reads an account's payee route
    // from it, and the checkout lanes exist to be refused by.
    let rail = Arc::new(ever_now_plugin_payments_fake::FakeRail::new());
    let mut state = AppState::new(Hub::new())
        .with_pool(pool().await?)
        .with_storage(Arc::new(store))
        .with_totp_key(Some(seed_key()))
        .with_checkout(ever_now_checkout::CheckoutDeps {
            backend: Arc::new(ever_now_checkout::backend::FakeBackend::new(rail)),
            scope: ever_now_plugin_host::MoneyScope::from_parts(None, None).expect("scope"),
            web_url: "http://web.test".to_owned(),
        });
    state.require_auth = true;
    Some(state.with_screen(
        Some(Arc::new(FixedScreen::pass())),
        Some("test-policy".to_owned()),
    ))
}

/// The key second factors are sealed with in these tests.
fn seed_key() -> ever_now_auth::SeedKey {
    use base64::Engine as _;
    ever_now_auth::SeedKey::from_base64(
        &base64::engine::general_purpose::STANDARD.encode([41_u8; 32]),
    )
    .expect("a 32-byte key")
}

/// The workspace's payees finish the rail's onboarding, as far as this deployment has been told:
/// the standing is written to the store the way the rail's `account.updated` notification writes
/// it. That stored copy is what `--resume` and the workspace API read.
async fn the_payee_can_receive(state: &AppState, workspace_id: &str) {
    let deps = state.checkout.as_ref().expect("a rail");
    let entity = deps.scope.platform_entity.clone();
    let mut conn = state
        .pool
        .as_ref()
        .expect("a pool")
        .acquire()
        .await
        .expect("a connection");
    let held = deps
        .backend
        .workspace_payees(&mut conn, &entity, workspace_id)
        .await
        .expect("the workspace's payees");
    assert!(!held.is_empty(), "a payee to finish onboarding");
    for one in held {
        let standing = ever_now_payments_api::PayeeStanding {
            position: one.record.position.clone(),
            can_receive: true,
            onboarding_complete: true,
            blocked_reason: None,
            outstanding: Vec::new(),
        };
        deps.backend
            .update_payee(&mut conn, &entity, &standing, OffsetDateTime::now_utc())
            .await
            .expect("the standing is stored");
    }
}

/// The owner finishes the take-over the product asks of them after accepting the terms: they
/// enrol a second factor, onboard the workspace's own payee and route every account the workspace
/// owns to it. The payee's onboarding at the rail is NOT finished by this: it is attached and
/// cannot receive yet. `--resume` wants that too ([`the_payee_can_receive`]).
async fn owner_routes_a_payee(state: &AppState, fx: &Fixture, workspace_id: &str) {
    use ever_now_auth::staff::{begin_enrolment, confirm_enrolment};
    use ever_now_auth::totp;
    let pool = state.pool.as_ref().expect("a pool");
    let key = seed_key();
    let earlier = OffsetDateTime::now_utc() - time::Duration::minutes(2);
    let mut conn = pool.acquire().await.expect("a connection");
    let owner = ever_now_auth::account_by_email(&mut conn, &fx.owner_email)
        .await
        .expect("read")
        .expect("the owner");
    let mut tx = conn.begin().await.expect("begin");
    begin_enrolment(&mut tx, &key, &owner, "Ever Now test", false, earlier)
        .await
        .expect("enrol");
    tx.commit().await.expect("commit");
    let row =
        sqlx::query("SELECT secret_cipher, secret_nonce FROM account_totp WHERE account_id = $1")
            .bind(&owner.id)
            .fetch_one(&mut *conn)
            .await
            .expect("a stored factor");
    let cipher: Vec<u8> = row.try_get("secret_cipher").expect("cipher");
    let nonce: Vec<u8> = row.try_get("secret_nonce").expect("nonce");
    let seed = key.open(&owner.id, &cipher, &nonce).expect("open");
    let step_of = |at: OffsetDateTime| totp::step_at(u64::try_from(at.unix_timestamp()).unwrap());
    let mut tx = conn.begin().await.expect("begin");
    confirm_enrolment(
        &mut tx,
        &key,
        &owner.id,
        &totp::code_at(&seed, step_of(earlier)),
        true,
        earlier,
    )
    .await
    .expect("confirm");
    tx.commit().await.expect("commit");
    // One code per 30-second step; the confirmation above used an earlier one.
    sqlx::query("UPDATE account_totp SET last_used_step = NULL WHERE account_id = $1")
        .bind(&owner.id)
        .execute(pool)
        .await
        .expect("rewind");
    let code = totp::code_at(&seed, step_of(OffsetDateTime::now_utc()));

    let session = session_of(state, &fx.owner_email).await;
    let as_owner = |method: &str, path: String, body: Value, factor: Option<&str>| {
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("x-ever-now-session", &session)
            .header("ever-now-workspace", workspace_id)
            .header("content-type", "application/json");
        if let Some(code) = factor {
            builder = builder.header("ever-now-second-factor", code);
        }
        builder
            .body(Body::from(body.to_string()))
            .expect("a request")
    };
    let (status, payee, bytes) = send(
        state,
        as_owner(
            "POST",
            "/v1/seller-workspace/payees/onboard".to_owned(),
            json!({ "country": "US" }),
            Some(&code),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let payee_id = payee["payee_id"].as_str().expect("a payee").to_owned();
    // Its sellers: the account that holds the workspace's page handle (spec 046) is not one, and
    // the route below answers 404 for it.
    let accounts: Vec<String> = sqlx::query_scalar(
        "SELECT a.id FROM account a
           JOIN workspace_account_request r ON r.account_id = a.id
          WHERE a.workspace_id = $1 ORDER BY a.id",
    )
    .bind(workspace_id)
    .fetch_all(pool)
    .await
    .expect("the workspace's accounts");
    for account in accounts {
        let (status, _, bytes) = send(
            state,
            as_owner(
                "PUT",
                format!("/v1/seller-workspace/accounts/{account}/payee"),
                json!({ "payee_id": payee_id }),
                None,
            ),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::OK,
            "{}",
            String::from_utf8_lossy(&bytes)
        );
    }
}

/// Pictures by URL, and how often each was asked for.
#[derive(Default)]
struct Pictures {
    by_url: std::sync::Mutex<HashMap<String, Vec<u8>>>,
    fetched: AtomicUsize,
    /// What this source says when asked whether two different encodings are one picture.
    same: AtomicBool,
}

impl Pictures {
    fn set(&self, url: &str, bytes: &[u8]) {
        self.by_url
            .lock()
            .expect("pictures")
            .insert(url.to_owned(), bytes.to_vec());
    }
}

impl ImageSource for Pictures {
    fn fetch<'a>(
        &'a self,
        url: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, String>> + Send + 'a>> {
        Box::pin(async move {
            self.fetched.fetch_add(1, Ordering::SeqCst);
            self.by_url
                .lock()
                .expect("pictures")
                .get(url)
                .cloned()
                .ok_or_else(|| "the host answered 404 Not Found".to_owned())
        })
    }

    fn same_picture(&self, _stored: &[u8], _fetched: &[u8]) -> bool {
        self.same.load(Ordering::SeqCst)
    }
}

/// A roster of one person, one agent and one team under handles nothing else holds, shaped like
/// the rows `deploy/rosters/example.json` carries.
struct Fixture {
    roster: Value,
    /// The handle of the workspace's public page (spec 046).
    page: String,
    human: String,
    agent: String,
    team: String,
    owner_email: String,
    pictures: Pictures,
}

fn avatar(handle: &str) -> String {
    format!("https://ever.tech/assets/{handle}.png")
}

fn fixture() -> Fixture {
    // Letters only after the label, so no two of the three can fold to one confusable skeleton.
    let tag = unique("r")
        .replace('0', "a")
        .replace('1', "b")
        .replace('5', "c")
        .replace('3', "d");
    let human = format!("hu-{tag}");
    let agent = format!("ag-{tag}");
    let team = format!("te-{tag}");
    let page = format!("pg-{tag}");
    // The third link is in a group the roster does not publish, as `ever.co/@handle` is in the
    // committed roster: in the file, and on no card until `link_groups` lists it.
    let links = |handle: &str, page: &str| {
        json!([
            {"kind": "operating_org", "url": "https://ever.tech", "label": "Ever Tech"},
            {"kind": "website", "url": page},
            {"kind": "custom", "url": format!("https://ever.co/@{handle}"),
             "label": format!("ever.co/@{handle}"), "group": "ever-co"},
        ])
    };
    let listing = |minor: i64| json!({"currency": "USD", "hourly_rate_minor": minor, "block_hours": [10, 20, 40]});
    let roster = json!({
        "version": 1,
        "roster": format!("test-{tag}"),
        "workspace": {"name": format!("Roster {tag}"), "handle": page},
        "sellers": [
            {
                "handle": human, "kind": "human", "display_name": "Mara L.",
                "tagline": "Full Stack Engineer",
                "bio": "Lead full-stack engineer based in Bulgaria.",
                "skills": ["JavaScript", "Node.js"],
                "links": links(&human, &format!("https://ever.tech/humans/{human}")),
                "listing": listing(4_900),
                "avatar_url": avatar(&human),
            },
            {
                "handle": agent, "kind": "agent", "display_name": "Quill Archer",
                "tagline": "Virtual Senior Full Stack Engineer",
                "bio": "Builds the screen and the API behind it.",
                "skills": ["TypeScript", "React"],
                "experience_summary": "Operated by Mara L. Good at: Figma-to-code.",
                "model_info": "Claude Code",
                "operated": true, "automated": false,
                "links": links(&agent, &format!("https://ever.tech/agents#{agent}")),
                "listing": listing(2_900),
                "avatar_url": avatar(&agent),
            },
            {
                "handle": team, "kind": "team", "display_name": "Rocket Desk",
                "tagline": "From idea to a shipped first version",
                "bio": "Mara L. leads a full-stack agent.",
                "skills": ["React", "Next.js"],
                "experience_summary": "Good for: MVPs and first versions.",
                "operated": true, "concurrency": 1,
                "members": [
                    {"handle": human, "display_name": "Mara L.", "kind": "human", "role": "lead", "is_lead": true},
                    {"handle": agent, "display_name": "Quill Archer", "kind": "agent", "role": "engineer", "operated": true},
                ],
                "links": links(&team, &format!("https://ever.tech/teams/{team}")),
                "listing": {"currency": "USD", "hourly_rate_minor": 6_900, "block_hours": [10, 20, 40], "billing_mode": "team_rate"},
            },
        ],
    });
    let pictures = Pictures::default();
    pictures.set(&avatar(&human), PNG);
    pictures.set(&avatar(&agent), PNG);
    Fixture {
        roster,
        owner_email: format!("{}@example.test", unique("owner")),
        page,
        human,
        agent,
        team,
        pictures,
    }
}

impl Fixture {
    fn parsed(&self) -> Roster {
        Roster::parse(&self.roster.to_string()).expect("the fixture roster parses")
    }

    fn options(&self, dry_run: bool) -> Options {
        Options {
            owner_email: self.owner_email.clone(),
            dry_run,
            avatar_hosts: DEFAULT_AVATAR_HOSTS
                .iter()
                .map(|host| (*host).to_owned())
                .collect(),
            digest: "test-digest".to_owned(),
            pause: None,
            staff_approve: None,
        }
    }

    async fn import(&self, state: &AppState, dry_run: bool) -> run::Report {
        run::import(
            state,
            &self.parsed(),
            &self.options(dry_run),
            &self.pictures,
        )
        .await
        .expect("the import runs")
    }

    fn handles(&self) -> Vec<String> {
        vec![self.human.clone(), self.agent.clone(), self.team.clone()]
    }

    /// Every name the roster asks the screen about: its sellers' handles and the page's.
    fn names(&self) -> Vec<String> {
        let mut names = self.handles();
        names.push(self.page.clone());
        names
    }
}

async fn send(state: &AppState, request: Request<Body>) -> (StatusCode, Value, Vec<u8>) {
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("the router cannot fail");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("a body")
        .to_vec();
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value, bytes)
}

async fn get(state: &AppState, path: &str) -> (StatusCode, Value, Vec<u8>) {
    send(
        state,
        Request::builder()
            .uri(path)
            .body(Body::empty())
            .expect("a request"),
    )
    .await
}

async fn public(state: &AppState, handle: &str) -> Value {
    let (status, value, _) = get(state, &format!("/v1/profiles/{handle}")).await;
    assert_eq!(status, StatusCode::OK, "{handle}: {value}");
    value
}

/// Everything an import can write for these handles and their owner, as comparable text: the
/// account rows, the cards with their versions and write times, the links, the members, the
/// listings, the workspaces with their audit logs, and the moderation queue's size for them.
async fn snapshot(state: &AppState, fx: &Fixture) -> String {
    let pool = state.pool.as_ref().expect("a pool");
    let handles = fx.handles();
    let mut out = Vec::new();
    for (label, sql) in [
        (
            "account",
            "SELECT string_agg(concat_ws('|', id, handle, workspace_id, deactivated_at::TEXT), ';' ORDER BY id)
               FROM account WHERE handle = ANY($1)",
        ),
        (
            "request",
            "SELECT string_agg(concat_ws('|', handle, kind, idempotency_key, account_id), ';' ORDER BY handle)
               FROM workspace_account_request WHERE handle = ANY($1)",
        ),
        (
            "profile",
            "SELECT string_agg(concat_ws('|', handle, version::TEXT, updated_at::TEXT, row_to_json(p)::TEXT), ';' ORDER BY handle)
               FROM p_profiles.profile p WHERE handle = ANY($1)",
        ),
        (
            "link",
            "SELECT string_agg(row_to_json(l)::TEXT, ';' ORDER BY handle, position)
               FROM p_profiles.link l WHERE handle = ANY($1)",
        ),
        (
            "member",
            "SELECT string_agg(row_to_json(m)::TEXT, ';' ORDER BY team_handle, position)
               FROM p_profiles.team_member m WHERE team_handle = ANY($1)",
        ),
        (
            "listing",
            "SELECT string_agg(row_to_json(l)::TEXT, ';' ORDER BY seller)
               FROM p_auction.listing l WHERE seller = ANY($1)",
        ),
        (
            "submission",
            "SELECT count(*)::TEXT FROM p_moderation.submission
              WHERE subject_id = ANY($1) OR subject_owner = ANY($1)",
        ),
    ] {
        let text: Option<String> = sqlx::query_scalar(sql)
            .bind(&handles)
            .fetch_one(pool)
            .await
            .unwrap_or_else(|error| panic!("{label}: {error}"));
        out.push(format!("{label}: {}", text.unwrap_or_default()));
    }
    let owned: Option<String> = sqlx::query_scalar(
        "SELECT string_agg(concat_ws('|', w.id, w.name, w.tos_version, w.tos_accepted_at::TEXT,
                                     (SELECT count(*) FROM workspace_audit a WHERE a.workspace_id = w.id)::TEXT,
                                     (SELECT string_agg(concat_ws(':', m.role, m.accepted_at::TEXT), ',')
                                        FROM workspace_member m WHERE m.workspace_id = w.id)),
                           ';' ORDER BY w.id)
           FROM workspace w JOIN account o ON o.id = w.owner_account_id WHERE o.email = $1",
    )
    .bind(&fx.owner_email)
    .fetch_one(pool)
    .await
    .expect("workspaces");
    out.push(format!("workspace: {}", owned.unwrap_or_default()));
    out.join("\n")
}

fn step<'a>(report: &'a run::Report, handle: &str) -> &'a run::SellerReport {
    report
        .sellers
        .iter()
        .find(|seller| seller.handle == handle)
        .unwrap_or_else(|| panic!("no report for {handle}"))
}

/// A session for the account behind `email`, which must exist.
async fn session_of(state: &AppState, email: &str) -> String {
    let pool = state.pool.as_ref().expect("a pool");
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    let account = ever_now_auth::account_by_email(&mut tx, email)
        .await
        .expect("read")
        .expect("the account");
    let session = ever_now_auth::create_session(&mut tx, &account.id, OffsetDateTime::now_utc())
        .await
        .expect("a session")
        .raw;
    tx.commit().await.expect("commit");
    session
}

fn as_session(session: &str, method: &str, path: &str, body: Option<&Value>) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .header("x-ever-now-session", session)
        .header("content-type", "application/json")
        .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
        .expect("a request")
}

/// The owner takes the workspace over the way the product has them do it: signed in with the
/// mailbox the import was given, accepting the seller terms themselves.
async fn owner_accepts(state: &AppState, fx: &Fixture, workspace_id: &str) {
    let session = session_of(state, &fx.owner_email).await;
    let (status, accepted, _) = send(
        state,
        as_session(
            &session,
            "POST",
            &format!("/v1/my/workspaces/{workspace_id}/accept"),
            Some(&json!({"accept_seller_terms": true})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{accepted}");
}

/// Whether `handle`'s listing is paused, read from the public market.
async fn is_paused(state: &AppState, handle: &str) -> bool {
    let (status, market, _) = get(state, &format!("/v1/sellers/{handle}/market")).await;
    assert_eq!(status, StatusCode::OK, "{market}");
    market["paused"]
        .as_bool()
        .expect("the market says whether it is paused")
}

/// A signed-in buyer asks for one block of `seller`'s time on the direct lane; the answer's status
/// and text.
async fn try_to_buy(state: &AppState, seller: &str) -> (StatusCode, String) {
    let pool = state.pool.as_ref().expect("a pool");
    let email = format!("{}@example.test", unique("buyer"));
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    ever_now_auth::find_or_create_account(&mut tx, &email)
        .await
        .expect("a buyer");
    tx.commit().await.expect("commit");
    drop(conn);
    let session = session_of(state, &email).await;
    let (status, _, bytes) = send(
        state,
        as_session(
            &session,
            "POST",
            &format!("/v1/sellers/{seller}/purchases"),
            Some(&json!({"offer": "block", "idempotency_key": unique("buy")})),
        ),
    )
    .await;
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// The reviews still open about `subjects` (as subject or owner) on `surface`; `None` for any.
async fn open_reviews(state: &AppState, subjects: &[String], surface: Option<&str>) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT id FROM p_moderation.submission
          WHERE (subject_id = ANY($1) OR subject_owner = ANY($1)) AND state = 'held'
            AND ($2::TEXT IS NULL OR surface = $2)
          ORDER BY id",
    )
    .bind(subjects)
    .bind(surface)
    .fetch_all(state.pool.as_ref().expect("a pool"))
    .await
    .expect("open reviews")
}

/// Staff decide `submissions`, through the store's own decision write.
async fn staff_decide(state: &AppState, submissions: &[String], approve: bool) {
    let mut conn = state
        .pool
        .as_ref()
        .expect("a pool")
        .acquire()
        .await
        .expect("a connection");
    for id in submissions {
        ever_now_plugin_moderation_ai::store::settle(
            &mut conn,
            id,
            approve,
            "staff-test",
            (!approve).then_some("not as written"),
            OffsetDateTime::now_utc(),
        )
        .await
        .expect("a decision");
    }
}

/// A state like `state` whose screen holds everything it is asked.
fn holding(state: &AppState) -> AppState {
    state.clone().with_screen(
        Some(Arc::new(FixedScreen::new(Verdict::Unsure {
            categories: Vec::new(),
        }))),
        Some("test-policy".to_owned()),
    )
}

/// The first run lists the three sellers; the public projection of each says what the roster says
/// (the acceptance of spec 045 US1): a person, an agent and a team, each with its card, links,
/// fixed price with 10/20/40-hour blocks, and — for the two that have one — its picture.
#[tokio::test]
async fn a_first_run_lists_a_person_an_agent_and_a_team() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = fixture();
    let report = fx.import(&state, false).await;
    assert_eq!(report.owner, Step::Create, "{report:?}");
    assert_eq!(report.workspace, Step::Create);
    assert_eq!(report.problems(), 0, "{}", report.render());
    for handle in fx.handles() {
        let seller = step(&report, &handle);
        assert_eq!(seller.account, Step::Create, "{handle}");
        assert_eq!(seller.profile, Step::Create, "{handle}");
        assert_eq!(seller.listing, Step::Create, "{handle}");
        assert!(seller.held.is_empty(), "{handle}: {:?}", seller.held);
        assert_eq!(
            seller.selling,
            Some(false),
            "{handle}: nobody has accepted the seller terms, so it is listed and not on sale"
        );
    }
    assert!(report.is_complete(), "{}", report.render());
    // The owner is named without their address: the first character, the domain, the account id.
    assert_eq!(report.owner_masked, "o***@example.test");
    let rendered = report.render();
    assert!(!rendered.contains(&fx.owner_email), "{rendered}");
    assert!(
        rendered.contains(report.owner_account_id.as_deref().expect("the owner's id")),
        "{rendered}"
    );
    assert!(rendered.contains("listings: PAUSED"), "{rendered}");
    assert_eq!(step(&report, &fx.human).avatar, Step::Create);
    assert_eq!(step(&report, &fx.team).avatar, Step::NotManaged);

    // ── the person ──
    let human = public(&state, &fx.human).await;
    assert_eq!(human["display_name"], "Mara L.");
    assert_eq!(human["tagline"], "Full Stack Engineer");
    assert_eq!(human["kind"], "human");
    assert_eq!(human["badges"], json!(["human"]));
    assert_eq!(human["skills"], json!(["JavaScript", "Node.js"]));
    assert_eq!(human["links"][0]["kind"], "operating_org");
    assert_eq!(
        human["links"][1]["url"],
        format!("https://ever.tech/humans/{}", fx.human)
    );
    assert!(
        human["operated_by"].is_null(),
        "a person is not operated by anybody: {human}"
    );
    let picture = human["avatar_url"].as_str().expect("a picture");
    let (status, _, bytes) = get(&state, picture).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, PNG, "the bytes the roster's URL served");

    // ── the agent ──
    let agent = public(&state, &fx.agent).await;
    assert_eq!(agent["kind"], "agent");
    assert_eq!(agent["model_info"], "Claude Code");
    assert_eq!(
        agent["experience_summary"],
        "Operated by Mara L. Good at: Figma-to-code."
    );
    assert_eq!(agent["operated_by"]["name"], "Ever Tech", "{agent}");
    // No `ops` block in the roster, so no Operated mark: the kind badge alone.
    assert_eq!(agent["badges"], json!(["agent"]), "{agent}");

    // ── the team ──
    let team = public(&state, &fx.team).await;
    assert_eq!(team["kind"], "team");
    let members = team["members"].as_array().expect("members");
    assert_eq!(members.len(), 2, "{team}");
    assert_eq!(members[0]["display_name"], "Mara L.");
    assert_eq!(members[0]["is_lead"], true);
    assert_eq!(
        members[0]["href"],
        format!("/@{}", fx.human),
        "a member that is listed links"
    );
    assert_eq!(members[1]["operated"], true);
    assert!(team["avatar_url"].is_null());

    // ── what each sells ──
    for (handle, rate) in [
        (&fx.human, 4_900_i64),
        (&fx.agent, 2_900),
        (&fx.team, 6_900),
    ] {
        let (status, market, _) = get(&state, &format!("/v1/sellers/{handle}/market")).await;
        assert_eq!(status, StatusCode::OK, "{market}");
        assert_eq!(market["listing_mode"], "fixed_price", "{market}");
        // Listed, priced, and not on sale: nobody has accepted the seller terms yet.
        assert_eq!(market["mode"], "paused", "{market}");
        assert_eq!(market["list_price_minor"], rate);
        let totals: Vec<i64> = market["offers"]
            .as_array()
            .expect("offers")
            .iter()
            .map(|offer| offer["price_minor"].as_i64().expect("a price"))
            .collect();
        assert_eq!(
            totals,
            vec![rate, rate * 10, rate * 20, rate * 40],
            "no discount"
        );
    }
}

/// A second run of the same roster changes nothing at all — not a version, not a write time, not
/// an audit row, not a screening — and the control is a third run with one line and one rate
/// changed, which moves exactly those.
#[tokio::test]
async fn a_second_run_changes_nothing_and_a_changed_line_is_one_update() {
    let Some(pool) = pool().await else {
        return;
    };
    let screen = Arc::new(FixedScreen::pass());
    let root = std::env::temp_dir().join(unique("ever-now-roster-fs-"));
    let state = AppState::new(Hub::new())
        .with_pool(pool)
        .with_storage(Arc::new(
            ever_now_plugin_storage_fs::FsStore::new(&root).expect("a store"),
        ))
        .with_screen(Some(screen.clone()), Some("test-policy".to_owned()));
    let mut fx = fixture();
    fx.import(&state, false).await;
    let before = snapshot(&state, &fx).await;
    let asked = screen.calls();
    assert!(
        asked > 0,
        "the control: the first run screened what it wrote"
    );

    let again = fx.import(&state, false).await;
    assert_eq!(again.changes(), 0, "{}", again.render());
    assert_eq!(again.problems(), 0);
    for handle in fx.handles() {
        let seller = step(&again, &handle);
        assert_eq!(seller.account, Step::Unchanged);
        assert_eq!(seller.profile, Step::Unchanged);
        assert_eq!(seller.listing, Step::Unchanged);
    }
    assert_eq!(step(&again, &fx.agent).avatar, Step::Unchanged);
    assert_eq!(
        snapshot(&state, &fx).await,
        before,
        "a re-run is a no-op, row for row"
    );
    assert_eq!(screen.calls(), asked, "and screens nothing");

    // The control: one tagline, one rate and one picture change.
    fx.roster["sellers"][0]["tagline"] = json!("Lead Full Stack Engineer");
    fx.roster["sellers"][1]["listing"]["hourly_rate_minor"] = json!(3_900);
    fx.pictures.set(&avatar(&fx.agent), OTHER_PNG);
    let changed = fx.import(&state, false).await;
    assert_eq!(
        step(&changed, &fx.human).profile,
        Step::Update(vec!["tagline".to_owned()])
    );
    assert_eq!(step(&changed, &fx.human).listing, Step::Unchanged);
    assert_eq!(
        step(&changed, &fx.agent).listing,
        Step::Update(vec!["price".to_owned()])
    );
    assert_eq!(
        step(&changed, &fx.agent).avatar,
        Step::Update(vec!["picture".to_owned()])
    );
    assert_eq!(step(&changed, &fx.team).profile, Step::Unchanged);
    assert_eq!(changed.changes(), 3, "{}", changed.render());
    assert_ne!(snapshot(&state, &fx).await, before);
    assert_eq!(
        public(&state, &fx.human).await["tagline"],
        "Lead Full Stack Engineer"
    );
    let (_, market, _) = get(&state, &format!("/v1/sellers/{}/market", fx.agent)).await;
    assert_eq!(market["list_price_minor"], 3_900);
}

/// A roster's `minimum_bid_minor` sells the hour by bids beside the hourly rate, off its hour blocks;
/// a sale that raised the floor is not undone by a re-run; and taking the line out puts the fixed
/// price back. The control is the neighbour without one, which stays at its fixed price throughout.
#[tokio::test]
async fn a_minimum_bid_sells_the_hour_by_bids_and_a_rerun_keeps_what_a_sale_did() {
    let Some(state) = app_state().await else {
        return;
    };
    let mut fx = fixture();
    fx.import(&state, false).await;
    let market = async |handle: &str| {
        let (status, market, _) = get(&state, &format!("/v1/sellers/{handle}/market")).await;
        assert_eq!(status, StatusCode::OK, "{market}");
        market
    };
    assert_eq!(market(&fx.human).await["list_price_minor"], 4_900);

    // Both a person and a team: a team bills by its rate, which a minimum bid sets aside.
    fx.roster["sellers"][0]["listing"]["minimum_bid_minor"] = json!(1_500);
    fx.roster["sellers"][2]["listing"]["minimum_bid_minor"] = json!(2_000);
    let set = fx.import(&state, false).await;
    assert_eq!(set.problems(), 0, "{}", set.render());
    let human = market(&fx.human).await;
    assert_eq!(human["floor_minor"], 1_500, "{human}");
    assert_eq!(human["standard_price_minor"], 4_900);
    assert_eq!(market(&fx.team).await["floor_minor"], 2_000);
    assert_eq!(market(&fx.agent).await["listing_mode"], "fixed_price");
    // The provider's page states both amounts, and adds nothing to a fixed price.
    let (_, page) = provider(&state, &fx.page).await;
    let offer = |row: usize| &page["sellers"][row]["offer"];
    assert_eq!(offer(0)["mode"], "auction", "{page}");
    assert_eq!(offer(0)["floor_minor"], 1_500);
    assert_eq!(offer(0)["standard_price_minor"], 4_900);
    assert_eq!(offer(1)["mode"], "fixed_price");
    assert!(offer(1).get("standard_price_minor").is_none(), "{page}");
    let again = fx.import(&state, false).await;
    assert_eq!(again.changes(), 0, "{}", again.render());

    // A buyer pays $20 for the hour and the floor follows (D9). The roster still says $15.
    let pool = state.pool.as_ref().expect("a pool");
    sqlx::query(
        "INSERT INTO p_auction.slot
             (id, seller, buyer, amount_minor, currency, start_at, end_at, status, charged_minor,
              capture_ref, release_state, settled_at)
         VALUES ($1, $2, 'someone', 2000, 'USD', now(), now() + interval '1 hour', 'scheduled',
                 2100, $1, 'none', now())",
    )
    .bind(unique("slot"))
    .bind(&fx.human)
    .execute(pool)
    .await
    .expect("a sale");
    let raise = async |floor: i64| {
        sqlx::query("UPDATE p_auction.listing SET floor_minor = $2 WHERE seller = $1")
            .bind(&fx.human)
            .bind(floor)
            .execute(pool)
            .await
            .expect("a floor");
    };
    raise(2_000).await;
    let kept = fx.import(&state, false).await;
    assert_eq!(kept.changes(), 0, "{}", kept.render());
    assert_eq!(market(&fx.human).await["floor_minor"], 2_000);
    let held = step(&kept, &fx.human).floor_held.clone();
    let words = held.expect("the run says why the roster's minimum is not the floor");
    assert!(words.contains("2000") || words.contains("20.00"), "{words}");
    assert!(words.contains("1500") || words.contains("15.00"), "{words}");
    // What the seller set above the last sale is the roster's to restate, down to that sale and
    // no further.
    raise(3_000).await;
    let restated = fx.import(&state, false).await;
    assert_eq!(restated.changes(), 1, "{}", restated.render());
    assert_eq!(market(&fx.human).await["floor_minor"], 2_000);
    // The controls: a floor no sale explains is the roster's to state, and a sale at a fixed price
    // is not one that bids made.
    sqlx::query("UPDATE p_auction.slot SET lane = 0 WHERE seller = $1")
        .bind(&fx.human)
        .execute(pool)
        .await
        .expect("a sale at a fixed price");
    raise(2_300).await;
    let restated = fx.import(&state, false).await;
    assert_eq!(restated.changes(), 1, "{}", restated.render());
    assert!(step(&restated, &fx.human).floor_held.is_none());
    assert_eq!(market(&fx.human).await["floor_minor"], 1_500);

    let listing = &mut fx.roster["sellers"][0]["listing"];
    listing
        .as_object_mut()
        .expect("a listing")
        .remove("minimum_bid_minor");
    fx.import(&state, false).await;
    let back = market(&fx.human).await;
    assert_eq!(back["listing_mode"], "fixed_price", "{back}");
    assert_eq!(back["offers"].as_array().map(Vec::len), Some(4));

    // Refused whole: a minimum that is no discount, and one under the minimum sale.
    for (minimum, why) in [(4_900, "under hourly_rate_minor"), (100, "minimum sale")] {
        fx.roster["sellers"][0]["listing"]["minimum_bid_minor"] = json!(minimum);
        let refused = run::import(&state, &fx.parsed(), &fx.options(false), &fx.pictures)
            .await
            .expect_err("a minimum bid that breaks a rule");
        assert!(refused.contains(why), "{refused}");
    }
}

/// A dry run reads, compares and reports — and writes nothing: no owner, no workspace, no account.
/// The control is the real run after it, which does what the dry run said it would.
#[tokio::test]
async fn a_dry_run_writes_nothing_and_says_what_the_run_then_does() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = fixture();
    let before = snapshot(&state, &fx).await;
    let dry = fx.import(&state, true).await;
    assert!(dry.dry_run);
    assert_eq!(dry.owner, Step::Create);
    assert_eq!(dry.workspace, Step::Create);
    assert!(dry.workspace_id.is_none());
    for handle in fx.handles() {
        assert_eq!(step(&dry, &handle).account, Step::Create, "{handle}");
        assert_eq!(step(&dry, &handle).profile, Step::Create);
        assert_eq!(step(&dry, &handle).listing, Step::Create);
    }
    assert!(dry.render().contains("would create"), "{}", dry.render());
    assert_eq!(snapshot(&state, &fx).await, before, "nothing was written");
    let owner: i64 = sqlx::query_scalar("SELECT count(*)::BIGINT FROM account WHERE email = $1")
        .bind(&fx.owner_email)
        .fetch_one(state.pool.as_ref().expect("a pool"))
        .await
        .expect("count");
    assert_eq!(owner, 0, "not even the owner's account");

    let real = fx.import(&state, false).await;
    let said: Vec<_> = dry
        .sellers
        .iter()
        .map(|s| (&s.account, &s.profile, &s.listing, &s.avatar))
        .collect();
    let did: Vec<_> = real
        .sellers
        .iter()
        .map(|s| (&s.account, &s.profile, &s.listing, &s.avatar))
        .collect();
    assert_eq!(said, did, "the run did what the dry run printed");
    assert_ne!(
        snapshot(&state, &fx).await,
        before,
        "the control: a real run writes"
    );

    // And once everything is as the roster says, the dry run says so.
    let settled = fx.import(&state, true).await;
    assert_eq!(settled.changes(), 0, "{}", settled.render());
}

/// The import provisions the workspace without the owner: no acceptance of the seller terms is on
/// record and the owner's membership is pending, so they read nothing until they accept — and the
/// accept is refused without the terms. Every write is audited as staff.
#[tokio::test]
async fn the_owner_accepts_the_terms_themselves_and_the_import_never_does() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = fixture();
    let report = fx.import(&state, false).await;
    assert!(!report.seller_terms_accepted);
    assert!(!report.owner_active);
    assert!(report.render().contains("seller terms: NOT accepted"));
    let workspace_id = report.workspace_id.clone().expect("a workspace");
    let pool = state.pool.as_ref().expect("a pool");

    let terms = sqlx::query("SELECT tos_version, tos_accepted_at FROM workspace WHERE id = $1")
        .bind(&workspace_id)
        .fetch_one(pool)
        .await
        .expect("the workspace");
    assert!(
        terms
            .try_get::<Option<String>, _>("tos_version")
            .expect("v")
            .is_none()
    );
    assert!(
        terms
            .try_get::<Option<OffsetDateTime>, _>("tos_accepted_at")
            .expect("at")
            .is_none()
    );
    let actors: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT DISTINCT actor_kind, actor_id, action FROM workspace_audit WHERE workspace_id = $1
          ORDER BY action",
    )
    .bind(&workspace_id)
    .fetch_all(pool)
    .await
    .expect("audit");
    let actions: Vec<&str> = actors
        .iter()
        .map(|(_, _, action)| action.as_str())
        .collect();
    assert_eq!(
        actions,
        [
            "account.create",
            "avatar.write",
            "listing.write",
            "page.claim",
            "page.name",
            "profile.write",
            "workspace.provision"
        ],
        "every kind of write is on the log"
    );
    assert!(
        actors
            .iter()
            .all(|(kind, id, _)| kind == "staff" && id == run::ACTOR),
        "and each is staff's: {actors:?}"
    );

    // The owner signs in with their own mailbox — the account the import created.
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    let owner = ever_now_auth::account_by_email(&mut tx, &fx.owner_email)
        .await
        .expect("read")
        .expect("the owner's account");
    let session = ever_now_auth::create_session(&mut tx, &owner.id, now)
        .await
        .expect("a session")
        .raw;
    tx.commit().await.expect("commit");
    let call = |method: &str, path: String, body: Option<Value>| {
        let builder = Request::builder()
            .method(method)
            .uri(path)
            .header("x-ever-now-session", &session)
            .header("content-type", "application/json");
        builder
            .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
            .expect("a request")
    };

    let (status, mine, _) = send(&state, call("GET", "/v1/my/workspaces".to_owned(), None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        mine["workspaces"],
        json!([]),
        "not theirs to use yet: {mine}"
    );
    assert_eq!(mine["invitations"][0]["id"], workspace_id);
    assert_eq!(mine["invitations"][0]["seller_terms_accepted"], false);
    let (status, _, _) = send(&state, call("GET", "/v1/seller-workspace".to_owned(), None)).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a pending owner reads nothing"
    );

    let accept = format!("/v1/my/workspaces/{workspace_id}/accept");
    let (status, _, body) = send(&state, call("POST", accept.clone(), None)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(String::from_utf8_lossy(&body).contains("seller_terms_required"));
    let (_, mine, _) = send(&state, call("GET", "/v1/my/workspaces".to_owned(), None)).await;
    assert_eq!(
        mine["workspaces"],
        json!([]),
        "a refused accept accepted nothing"
    );

    let (status, accepted, _) = send(
        &state,
        call("POST", accept, Some(json!({"accept_seller_terms": true}))),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{accepted}");
    assert_eq!(accepted["role"], "owner");
    let (status, overview, _) =
        send(&state, call("GET", "/v1/seller-workspace".to_owned(), None)).await;
    assert_eq!(status, StatusCode::OK, "{overview}");
    assert_eq!(overview["accounts"], 3);
    assert_eq!(overview["workspace"]["seller_terms_accepted"], true);
    // And what they have left to set up is theirs to read: this deployment can seal a second
    // factor (the state has a key), and this owner has enrolled none yet (spec 047).
    assert_eq!(
        overview["caller"]["second_factor"],
        json!({"available": true, "staff": false, "enrolled": false, "recovery_codes_left": 0}),
        "{overview}"
    );
    let version: Option<String> =
        sqlx::query_scalar("SELECT tos_version FROM workspace WHERE id = $1")
            .bind(&workspace_id)
            .fetch_one(pool)
            .await
            .expect("the workspace");
    assert!(
        version.is_some(),
        "the owner's accept is what records the terms"
    );

    // A later run finds the same workspace and reports what the owner did.
    let later = fx.import(&state, false).await;
    assert_eq!(later.workspace, Step::Unchanged);
    assert_eq!(later.workspace_id.as_deref(), Some(workspace_id.as_str()));
    assert!(later.seller_terms_accepted && later.owner_active);
}

/// A handle somebody else holds is one row skipped with its reason; its neighbours are written,
/// and nothing of the held account is touched.
#[tokio::test]
async fn a_handle_held_elsewhere_skips_that_row_only() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = fixture();
    let pool = state.pool.as_ref().expect("a pool");
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    let (stranger, _) = ever_now_auth::find_or_create_account(
        &mut tx,
        &format!("{}@example.test", unique("stranger")),
    )
    .await
    .expect("a stranger");
    ever_now_auth::claim_handle(&mut tx, &stranger.id, &fx.agent)
        .await
        .expect("the stranger's handle");
    tx.commit().await.expect("commit");

    let report = fx.import(&state, false).await;
    assert_eq!(report.problems(), 1, "{}", report.render());
    let skipped = step(&report, &fx.agent);
    assert!(
        matches!(&skipped.account, Step::Skipped(why) if why.contains("outside this workspace")),
        "{skipped:?}"
    );
    assert!(matches!(skipped.profile, Step::Skipped(_)));
    assert_eq!(
        step(&report, &fx.human).account,
        Step::Create,
        "the control"
    );
    assert_eq!(step(&report, &fx.team).profile, Step::Create);
    let (status, _, _) = get(&state, &format!("/v1/profiles/{}", fx.agent)).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "no card was written onto a stranger's handle"
    );
    let holder: String = sqlx::query_scalar("SELECT id FROM account WHERE handle = $1")
        .bind(&fx.agent)
        .fetch_one(pool)
        .await
        .expect("the holder");
    assert_eq!(holder, stranger.id);
    // The team still names the agent — by name only. Its handle is a stranger's now, and a member
    // row carrying it would link the team page to the stranger.
    let team = public(&state, &fx.team).await;
    assert_eq!(team["members"][1]["display_name"], "Quill Archer", "{team}");
    assert!(team["members"][1]["handle"].is_null(), "{team}");
    assert!(team["members"][1]["href"].is_null(), "{team}");
    assert_eq!(
        team["members"][0]["href"],
        format!("/@{}", fx.human),
        "the control: a member this run listed is named by handle and links"
    );
}

/// The Operated mark is per environment: a run whose roster carries the `ops` block writes it, a
/// later run without the block leaves it, and it only ever lands on a seller the roster marks
/// operated.
#[tokio::test]
async fn the_operated_mark_arrives_with_the_ops_block_and_stays_without_it() {
    let Some(state) = app_state().await else {
        return;
    };
    let mut fx = fixture();
    fx.import(&state, false).await;
    assert_eq!(public(&state, &fx.agent).await["badges"], json!(["agent"]));

    fx.roster["ops"] = json!({
        "instance_url": "https://ops-app.ever.co",
        "provider_ref": "prov-1",
        "refs": {(fx.agent.clone()): "agent-77"},
    });
    let with_ops = fx.import(&state, false).await;
    assert_eq!(
        step(&with_ops, &fx.agent).profile,
        Step::Update(vec!["managed_by".to_owned(), "ever_ops_link".to_owned()])
    );
    assert_eq!(
        step(&with_ops, &fx.human).profile,
        Step::Unchanged,
        "a person is not operated"
    );
    assert_eq!(
        public(&state, &fx.agent).await["badges"],
        json!(["agent", "ops"])
    );
    assert_eq!(
        public(&state, &fx.team).await["badges"],
        json!(["team", "ops"])
    );
    assert_eq!(public(&state, &fx.human).await["badges"], json!(["human"]));
    let link: Value =
        sqlx::query_scalar("SELECT ever_ops_link FROM p_profiles.profile WHERE handle = $1")
            .bind(&fx.agent)
            .fetch_one(state.pool.as_ref().expect("a pool"))
            .await
            .expect("the link");
    assert_eq!(
        link,
        json!({"instance_url": "https://ops-app.ever.co", "kind": "agent", "ref": "agent-77", "provider_ref": "prov-1"})
    );
    // Private: on no public read.
    assert!(
        public(&state, &fx.agent)
            .await
            .get("ever_ops_link")
            .is_none()
    );

    fx.roster.as_object_mut().expect("an object").remove("ops");
    let without = fx.import(&state, false).await;
    assert_eq!(without.changes(), 0, "{}", without.render());
    assert_eq!(
        public(&state, &fx.agent).await["badges"],
        json!(["agent", "ops"])
    );
}

/// What the import refuses or reports rather than writing around: a picture that is not an avatar
/// (the card and listing still land), a screen that holds a handle (no account exists), and a
/// process with no screen at all (nothing is written).
#[tokio::test]
async fn a_bad_picture_a_held_handle_and_a_missing_screen_are_reported_not_worked_around() {
    let Some(state) = app_state().await else {
        return;
    };
    // ── a picture over the cap, and one that is not an image ──
    let fx = fixture();
    fx.pictures
        .set(&avatar(&fx.human), &[PNG, &vec![0_u8; 600 * 1024]].concat());
    fx.pictures
        .set(&avatar(&fx.agent), b"<html>not a picture</html>");
    let report = fx.import(&state, false).await;
    assert!(
        matches!(&step(&report, &fx.human).avatar, Step::Failed(why) if why.contains("at most 512 KB")),
        "{report:?}"
    );
    assert!(
        matches!(&step(&report, &fx.agent).avatar, Step::Failed(why) if why.contains("not a PNG")),
        "{report:?}"
    );
    assert_eq!(
        step(&report, &fx.human).profile,
        Step::Create,
        "the card is still written"
    );
    assert!(public(&state, &fx.human).await["avatar_url"].is_null());
    assert_eq!(report.problems(), 2);

    // ── a screen that holds everything: the name is filed for review and no account exists ──
    let holding = holding(&state);
    let held = fixture();
    let report = held.import(&holding, false).await;
    for handle in held.handles() {
        let seller = step(&report, &handle);
        assert!(
            matches!(&seller.account, Step::Skipped(why) if why.contains("held for review")),
            "{report:?}"
        );
        assert_eq!(
            seller.held,
            ["handle"],
            "this run filed the name: {seller:?}"
        );
    }
    assert!(!report.is_complete(), "a held name is not a finished run");
    let accounts: i64 =
        sqlx::query_scalar("SELECT count(*)::BIGINT FROM account WHERE handle = ANY($1)")
            .bind(held.handles())
            .fetch_one(state.pool.as_ref().expect("a pool"))
            .await
            .expect("count");
    assert_eq!(accounts, 0, "a held name is not an account");
    // The control: once staff have approved the names, the same roster is listed.
    let names = open_reviews(&state, &held.names(), Some("handle")).await;
    assert_eq!(
        names.len(),
        4,
        "one open review per name, the page's included"
    );
    staff_decide(&state, &names, true).await;
    let cleared = held.import(&state, false).await;
    assert_eq!(cleared.problems(), 0, "{}", cleared.render());

    // ── no screen at all: refused before anything is written; a dry run is still allowed ──
    let unscreened = state.clone().with_screen(None, None);
    let fresh = fixture();
    let refused = run::import(
        &unscreened,
        &fresh.parsed(),
        &fresh.options(false),
        &fresh.pictures,
    )
    .await
    .expect_err("a run with no screen");
    assert!(refused.contains("no moderation screen"), "{refused}");
    let owner: i64 = sqlx::query_scalar("SELECT count(*)::BIGINT FROM account WHERE email = $1")
        .bind(&fresh.owner_email)
        .fetch_one(state.pool.as_ref().expect("a pool"))
        .await
        .expect("count");
    assert_eq!(owner, 0);
    assert!(
        run::import(
            &unscreened,
            &fresh.parsed(),
            &fresh.options(true),
            &fresh.pictures
        )
        .await
        .is_ok()
    );
}

/// A link whose page does not exist yet is in the roster and on no card: a grouped link is written
/// only when the roster's `link_groups` lists its group. Listing the group is one update per card,
/// and taking it out again removes the link — the file says what is published.
#[tokio::test]
async fn a_grouped_link_is_published_only_when_the_roster_lists_its_group() {
    let Some(state) = app_state().await else {
        return;
    };
    let mut fx = fixture();
    let urls = |card: &Value| -> Vec<String> {
        card["links"]
            .as_array()
            .expect("links")
            .iter()
            .map(|link| link["url"].as_str().expect("a url").to_owned())
            .collect()
    };
    fx.import(&state, false).await;
    for handle in fx.handles() {
        let published = urls(&public(&state, &handle).await);
        assert_eq!(published.len(), 2, "{handle}: {published:?}");
        assert!(
            published
                .iter()
                .all(|url| url.starts_with("https://ever.tech")),
            "{handle}: no link to a page that is not there: {published:?}"
        );
    }

    fx.roster["link_groups"] = json!(["ever-co"]);
    let listed = fx.import(&state, false).await;
    for handle in fx.handles() {
        assert_eq!(
            step(&listed, &handle).profile,
            Step::Update(vec!["links".to_owned()]),
            "{handle}"
        );
        assert_eq!(
            urls(&public(&state, &handle).await)[2],
            format!("https://ever.co/@{handle}"),
            "the control: the same file with the group listed publishes it"
        );
    }
    assert_eq!(fx.import(&state, false).await.changes(), 0, "and it stays");

    fx.roster["link_groups"] = json!([]);
    let withdrawn = fx.import(&state, false).await;
    assert_eq!(
        step(&withdrawn, &fx.human).profile,
        Step::Update(vec!["links".to_owned()])
    );
    assert_eq!(urls(&public(&state, &fx.human).await).len(), 2);
}

/// The rule that replaced a flag: until the workspace's owner has accepted the seller terms, every
/// listing an import writes is paused, whatever the run was asked — so a seller first listed by a
/// later plain run is not on sale with nobody who agreed to sell it. A purchase is refused,
/// `--resume` is refused with nothing written, and a plain re-run leaves everything paused. Once
/// the owner has accepted, a pause is theirs and the operator's again.
#[tokio::test]
async fn listings_stay_paused_until_the_owner_has_accepted_the_seller_terms() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = fixture();
    let run_with = |pause: Option<bool>| {
        let mut options = fx.options(false);
        options.pause = pause;
        options
    };

    // A PLAIN run — no flag at all — on a workspace nobody has accepted.
    let first = fx.import(&state, false).await;
    assert_eq!(first.problems(), 0, "{}", first.render());
    assert!(!first.seller_terms_accepted);
    for handle in fx.handles() {
        assert_eq!(step(&first, &handle).selling, Some(false), "{handle}");
        assert!(
            is_paused(&state, &handle).await,
            "{handle} is listed and not on sale"
        );
        // Public all the same: the card and what it would cost.
        let card = public(&state, &handle).await;
        assert_eq!(card["offer"]["paused"], true, "{card}");
    }
    assert!(first.render().contains("[paused]"), "{}", first.render());

    // A buyer cannot buy it: the purchase is answered `rejected`, with the pause as the reason.
    let (_, refusal) = try_to_buy(&state, &fx.human).await;
    assert!(refusal.contains(r#""outcome":"rejected""#), "{refusal}");
    assert!(refusal.contains("not selling right now"), "{refusal}");

    // `--resume` is refused whole, and writes nothing.
    let before = snapshot(&state, &fx).await;
    let refused = run::import(&state, &fx.parsed(), &run_with(Some(false)), &fx.pictures)
        .await
        .expect_err("a resume before the terms are accepted");
    assert!(refused.contains("--resume is refused"), "{refused}");
    assert!(refused.contains("Nothing was written"), "{refused}");
    assert_eq!(snapshot(&state, &fx).await, before);

    // A seller that reaches its listing only on a LATER plain run (here: its listing is gone, as
    // after a run that stopped half way) is listed paused too. This is the hole the rule closes.
    for table in ["block_offer", "listing"] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "DELETE FROM p_auction.{table} WHERE seller = $1"
        )))
        .bind(&fx.agent)
        .execute(state.pool.as_ref().expect("a pool"))
        .await
        .expect("remove one listing");
    }
    let later = fx.import(&state, false).await;
    assert_eq!(step(&later, &fx.agent).listing, Step::Create, "{later:?}");
    assert_eq!(step(&later, &fx.agent).selling, Some(false));
    assert!(
        is_paused(&state, &fx.agent).await,
        "listed by a later plain run, and paused"
    );
    // And a plain re-run after that leaves every one of them paused.
    let again = fx.import(&state, false).await;
    assert_eq!(again.changes(), 0, "{}", again.render());
    for handle in fx.handles() {
        assert!(is_paused(&state, &handle).await, "{handle}");
    }
    // A listing somebody un-paused by another road is paused again by the next run: the rule is
    // about what the import leaves behind, not about what it created.
    sqlx::query("UPDATE p_auction.listing SET paused = FALSE WHERE seller = $1")
        .bind(&fx.team)
        .execute(state.pool.as_ref().expect("a pool"))
        .await
        .expect("un-pause one listing");
    let repaused = fx.import(&state, false).await;
    assert_eq!(
        step(&repaused, &fx.team).listing,
        Step::Update(vec!["paused".to_owned()])
    );
    assert!(is_paused(&state, &fx.team).await);

    // ── the owner accepts: the control for everything above ──
    owner_accepts(
        &state,
        &fx,
        first.workspace_id.as_deref().expect("a workspace"),
    )
    .await;
    // No flag: the pause is not the roster's to state, so it stays as it stands.
    let kept = fx.import(&state, false).await;
    assert!(kept.seller_terms_accepted);
    assert_eq!(kept.changes(), 0, "{}", kept.render());
    assert!(is_paused(&state, &fx.human).await);
    assert!(
        !kept.render().contains("listings: PAUSED"),
        "{}",
        kept.render()
    );

    // A listing a plain run CREATES is created paused, accepted terms or not: one new seller
    // must not go on sale beside the paused ones because the run that listed it carried no flag.
    for table in ["block_offer", "listing"] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "DELETE FROM p_auction.{table} WHERE seller = $1"
        )))
        .bind(&fx.agent)
        .execute(state.pool.as_ref().expect("a pool"))
        .await
        .expect("remove one listing");
    }
    let created = fx.import(&state, false).await;
    assert_eq!(step(&created, &fx.agent).listing, Step::Create);
    assert_eq!(step(&created, &fx.agent).selling, Some(false));
    assert!(is_paused(&state, &fx.agent).await);

    // Selling starts by an explicit resume, and only where the money has somewhere to go. With no
    // payee routed, `--resume` skips every account and nothing goes on sale.
    let unrouted = run::import(&state, &fx.parsed(), &run_with(Some(false)), &fx.pictures)
        .await
        .expect("a resume with no payee routed");
    for handle in fx.handles() {
        assert!(
            matches!(&step(&unrouted, &handle).listing, Step::Skipped(why) if why.contains("no payee is routed")),
            "{}",
            unrouted.render()
        );
        assert_eq!(step(&unrouted, &handle).selling, Some(false), "{handle}");
        assert!(is_paused(&state, &handle).await, "{handle}");
    }
    assert_eq!(unrouted.problems(), 3);
    // And a process that composed no rail cannot see a route at all, so it refuses to resume.
    let mut no_rail = state.clone();
    no_rail.checkout = None;
    let refused = run::import(&no_rail, &fx.parsed(), &run_with(Some(false)), &fx.pictures)
        .await
        .expect_err("a resume from a process with no rail");
    assert!(refused.contains("no payment rail"), "{refused}");

    // The owner attaches a payee and routes the accounts to it. Routed is not payable: the
    // payee has not finished the rail's onboarding, so a sale's share would be refused there.
    // Staff must not put on sale what the owner could not: each account is skipped with that
    // reason, the run goes on to the next, and nothing sells.
    let workspace_id = first.workspace_id.as_deref().expect("a workspace");
    owner_routes_a_payee(&state, &fx, workspace_id).await;
    let onboarding = run::import(&state, &fx.parsed(), &run_with(Some(false)), &fx.pictures)
        .await
        .expect("a resume while the payee cannot receive");
    for handle in fx.handles() {
        assert!(
            matches!(&step(&onboarding, &handle).listing, Step::Skipped(why)
                if why.contains("payee cannot receive payouts yet")),
            "{}",
            onboarding.render()
        );
        assert_eq!(step(&onboarding, &handle).selling, Some(false), "{handle}");
        assert!(is_paused(&state, &handle).await, "{handle}");
    }
    assert_eq!(
        onboarding.problems(),
        3,
        "one per account, and the run went on"
    );
    assert!(
        onboarding.render().contains("0 selling, 3 paused"),
        "{}",
        onboarding.render()
    );

    // The payee can receive: the control.
    the_payee_can_receive(&state, workspace_id).await;
    let resumed = run::import(&state, &fx.parsed(), &run_with(Some(false)), &fx.pictures)
        .await
        .expect("a resume once the owner has accepted and routed a payee");
    for handle in fx.handles() {
        assert_eq!(
            step(&resumed, &handle).listing,
            Step::Update(vec!["paused".to_owned()]),
            "{handle}"
        );
        assert_eq!(step(&resumed, &handle).selling, Some(true), "{handle}");
        assert!(!is_paused(&state, &handle).await, "{handle} sells");
    }
    assert!(
        resumed.render().contains("[selling]"),
        "{}",
        resumed.render()
    );
    // The same purchase is no longer refused as "not selling": whatever stops it now (this test
    // has no payment instrument), it is not the pause.
    let (_, answer) = try_to_buy(&state, &fx.human).await;
    assert!(!answer.contains("not selling right now"), "{answer}");
    // The control for "no flag keeps it": a live listing stays live too.
    let still = fx.import(&state, false).await;
    assert_eq!(still.changes(), 0);
    assert!(!is_paused(&state, &fx.agent).await);

    // And an operator may still pause a workspace whose owner has accepted.
    let paused = run::import(&state, &fx.parsed(), &run_with(Some(true)), &fx.pictures)
        .await
        .expect("a pause");
    assert_eq!(step(&paused, &fx.human).selling, Some(false));
    assert!(is_paused(&state, &fx.human).await);
}

/// `--resume` meets a deactivated account the way the workspace route does: that account is
/// skipped with the route's own reason and stays paused, and its neighbours are resumed.
#[tokio::test]
async fn a_resume_skips_a_deactivated_account() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = fixture();
    let first = fx.import(&state, false).await;
    let workspace_id = first.workspace_id.as_deref().expect("a workspace");
    owner_accepts(&state, &fx, workspace_id).await;
    owner_routes_a_payee(&state, &fx, workspace_id).await;
    the_payee_can_receive(&state, workspace_id).await;
    sqlx::query("UPDATE account SET deactivated_at = now() WHERE handle = $1")
        .bind(&fx.agent)
        .execute(state.pool.as_ref().expect("a pool"))
        .await
        .expect("deactivate one account");

    let mut options = fx.options(false);
    options.pause = Some(false);
    let resumed = run::import(&state, &fx.parsed(), &options, &fx.pictures)
        .await
        .expect("a resume");
    assert!(
        matches!(&step(&resumed, &fx.agent).listing, Step::Skipped(why) if why.contains("reactivate")),
        "{resumed:?}"
    );
    assert_eq!(step(&resumed, &fx.agent).selling, Some(false));
    assert_eq!(resumed.problems(), 1, "{}", resumed.render());
    let paused: bool = sqlx::query_scalar("SELECT paused FROM p_auction.listing WHERE seller = $1")
        .bind(&fx.agent)
        .fetch_one(state.pool.as_ref().expect("a pool"))
        .await
        .expect("the listing");
    assert!(paused, "a deactivated account's sales are not resumed");
    // The control: the accounts beside it are.
    assert!(!is_paused(&state, &fx.human).await);
    assert_eq!(step(&resumed, &fx.human).selling, Some(true));
}

/// A line the screen held is one question to staff, however often the import runs: a re-run of
/// the same bytes files nothing, moves no version and writes no audit row, and says `held,
/// unchanged`. A line staff rejected stays rejected: nothing is filed, and the run is not
/// complete until the roster says something else.
#[tokio::test]
async fn a_rerun_files_nothing_for_a_line_that_waits_for_staff_or_was_rejected() {
    let Some(state) = app_state().await else {
        return;
    };
    let mut fx = fixture();
    fx.import(&state, false).await;
    let holding = holding(&state);

    // The roster changes one bio and one tagline; the screen holds both.
    fx.roster["sellers"][0]["bio"] = json!("Lead engineer. Ask me about anything.");
    fx.roster["sellers"][0]["tagline"] = json!("Engineer for hire");
    let filed = fx.import(&holding, false).await;
    let human = step(&filed, &fx.human);
    assert_eq!(human.held, ["tagline", "bio"], "{}", filed.render());
    assert!(human.held_unchanged.is_empty() && human.rejected.is_empty());
    assert!(!filed.is_complete());
    assert_eq!(
        public(&state, &fx.human).await["bio"],
        "Lead full-stack engineer based in Bulgaria.",
        "a held line is not published: the live one keeps showing"
    );
    let waiting = open_reviews(&state, std::slice::from_ref(&fx.human), None).await;
    assert_eq!(waiting.len(), 2);

    // The same roster again, twice — once with the screen that holds, once with the one that
    // would now pass. Neither asks, files or writes anything.
    let before = snapshot(&state, &fx).await;
    for (label, screen) in [("holding", &holding), ("passing", &state)] {
        let again = fx.import(screen, false).await;
        let human = step(&again, &fx.human);
        assert_eq!(
            human.profile,
            Step::Unchanged,
            "{label}: {}",
            again.render()
        );
        assert!(human.held.is_empty(), "{label}: nothing new was filed");
        assert_eq!(human.held_unchanged, ["tagline", "bio"], "{label}");
        assert_eq!(again.changes(), 0, "{label}: {}", again.render());
        assert!(!again.is_complete(), "{label}: lines still wait");
        assert!(
            again.render().contains("held, unchanged: tagline, bio"),
            "{label}"
        );
        assert_eq!(snapshot(&state, &fx).await, before, "{label}: row for row");
        assert_eq!(
            open_reviews(&state, std::slice::from_ref(&fx.human), None).await,
            waiting,
            "{label}: the same two reviews, not copies of them"
        );
    }
    // A dry run says the same and promises no update.
    let dry = fx.import(&state, true).await;
    assert_eq!(
        step(&dry, &fx.human).profile,
        Step::Unchanged,
        "{}",
        dry.render()
    );
    assert_eq!(step(&dry, &fx.human).held_unchanged, ["tagline", "bio"]);

    // Staff reject both. The import does not ask again, and does not converge by itself.
    staff_decide(&state, &waiting, false).await;
    let before = snapshot(&state, &fx).await;
    for _ in 0..2 {
        let rejected = fx.import(&state, false).await;
        let human = step(&rejected, &fx.human);
        assert_eq!(human.profile, Step::Unchanged, "{}", rejected.render());
        assert_eq!(human.rejected, ["tagline", "bio"]);
        assert!(human.held.is_empty() && human.held_unchanged.is_empty());
        assert_eq!(rejected.rejected(), 2);
        assert!(
            !rejected.is_complete(),
            "a rejected line is not a finished run"
        );
        assert!(
            rejected
                .render()
                .contains("REJECTED by staff: tagline, bio")
        );
        assert_eq!(
            snapshot(&state, &fx).await,
            before,
            "nothing filed, nothing written"
        );
    }

    // The control: the roster says something else, and that is one update.
    fx.roster["sellers"][0]["bio"] = json!("Lead full-stack engineer.");
    fx.roster["sellers"][0]["tagline"] = json!("Full Stack Engineer");
    let reworded = fx.import(&state, false).await;
    assert_eq!(
        step(&reworded, &fx.human).profile,
        Step::Update(vec!["bio".to_owned()]),
        "{}",
        reworded.render()
    );
    assert!(reworded.is_complete(), "{}", reworded.render());
    assert_eq!(
        public(&state, &fx.human).await["bio"],
        "Lead full-stack engineer."
    );
}

/// A name staff rejected reads as rejected — not as "held for review" — on the run and on the dry
/// run, and is not filed again; a name still waiting is not filed again either.
#[tokio::test]
async fn a_name_that_waits_or_was_rejected_is_not_filed_again() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = fixture();
    fx.import(&holding(&state), false).await;
    let names = open_reviews(&state, &fx.handles(), Some("handle")).await;
    assert_eq!(names.len(), 3);
    let submissions = || async {
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*)::BIGINT FROM p_moderation.submission
              WHERE subject_id = ANY($1) AND surface = 'handle'",
        )
        .bind(fx.handles())
        .fetch_one(state.pool.as_ref().expect("a pool"))
        .await
        .expect("count");
        count
    };
    assert_eq!(submissions().await, 3);

    // Still waiting: a re-run — with a screen that would now pass — files nothing and says so.
    let waiting = fx.import(&state, false).await;
    for handle in fx.handles() {
        let seller = step(&waiting, &handle);
        assert!(
            matches!(&seller.account, Step::Skipped(why) if why.contains("waiting for staff")),
            "{seller:?}"
        );
        assert_eq!(seller.held_unchanged, ["handle"]);
        assert!(seller.held.is_empty());
    }
    assert_eq!(submissions().await, 3, "the same three reviews");

    // Staff reject the person's name and approve the other two.
    let of = |handle: &str| {
        let handle = handle.to_owned();
        let state = state.clone();
        async move { open_reviews(&state, &[handle], Some("handle")).await }
    };
    staff_decide(&state, &of(&fx.human).await, false).await;
    staff_decide(&state, &of(&fx.agent).await, true).await;
    staff_decide(&state, &of(&fx.team).await, true).await;
    for dry_run in [true, false] {
        let report = fx.import(&state, dry_run).await;
        let rejected = step(&report, &fx.human);
        assert!(
            matches!(&rejected.account, Step::Skipped(why) if why.contains("rejected by staff")),
            "dry_run={dry_run}: {rejected:?}"
        );
        assert!(
            !format!("{:?}", rejected.account).contains("held for review"),
            "a rejection is not a hold"
        );
        assert_eq!(rejected.rejected, ["handle"]);
        assert!(!report.is_complete());
    }
    assert_eq!(
        submissions().await,
        3,
        "nothing was filed for a rejected name"
    );
    // The control: the two names staff approved are accounts now.
    let accounts: Vec<String> =
        sqlx::query_scalar("SELECT handle FROM account WHERE handle = ANY($1) ORDER BY handle")
            .bind(fx.handles())
            .fetch_all(state.pool.as_ref().expect("a pool"))
            .await
            .expect("accounts");
    let mut approved = vec![fx.agent.clone(), fx.team.clone()];
    approved.sort();
    assert_eq!(accounts, approved);
}

/// The roster's workspace is the one that owns its sellers. A run that names another owner finds
/// it all the same — it does not provision a second, empty workspace and skip every row — and
/// says whose it is; sellers spread over two workspaces are refused whole, each one named.
#[tokio::test]
async fn the_workspace_is_found_by_its_sellers_whoever_the_run_names_as_owner() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool");
    let fx = fixture();
    let first = fx.import(&state, false).await;
    let workspace_id = first.workspace_id.clone().expect("a workspace");
    let name = fx.roster["workspace"]["name"]
        .as_str()
        .expect("a name")
        .to_owned();
    let workspaces = || async {
        let count: i64 =
            sqlx::query_scalar("SELECT count(*)::BIGINT FROM workspace WHERE name = $1")
                .bind(&name)
                .fetch_one(pool)
                .await
                .expect("count");
        count
    };
    assert_eq!(workspaces().await, 1);

    // The same roster, a different address: a second owner.
    let other = format!("{}@elsewhere.test", unique("second"));
    let mut options = fx.options(false);
    options.owner_email.clone_from(&other);
    let second = run::import(&state, &fx.parsed(), &options, &fx.pictures)
        .await
        .expect("a run naming another owner");
    assert_eq!(second.workspace_id.as_deref(), Some(workspace_id.as_str()));
    assert_eq!(second.workspace, Step::Unchanged);
    assert_eq!(second.changes(), 0, "{}", second.render());
    assert_eq!(
        second.problems(),
        0,
        "no row was skipped: {}",
        second.render()
    );
    assert_eq!(
        second.owner_account_id, first.owner_account_id,
        "the real owner"
    );
    assert_eq!(second.owner_masked, "o***@example.test");
    assert!(
        second
            .notes
            .iter()
            .any(|note| note.contains("found by the sellers")
                && note.contains("s***@elsewhere.test")),
        "{:?}",
        second.notes
    );
    assert!(!second.render().contains(&other), "{}", second.render());
    assert_eq!(workspaces().await, 1, "no second workspace");
    let stray: i64 = sqlx::query_scalar("SELECT count(*)::BIGINT FROM account WHERE email = $1")
        .bind(&other)
        .fetch_one(pool)
        .await
        .expect("count");
    assert_eq!(stray, 0, "and no account for the address that was not used");

    // After a rename the workspace is still found, and its name is left to its owner.
    sqlx::query("UPDATE workspace SET name = 'Renamed by its owner' WHERE id = $1")
        .bind(&workspace_id)
        .execute(pool)
        .await
        .expect("rename");
    let renamed = fx.import(&state, false).await;
    assert_eq!(renamed.workspace_id.as_deref(), Some(workspace_id.as_str()));
    assert_eq!(renamed.changes(), 0, "{}", renamed.render());
    assert!(
        renamed
            .notes
            .iter()
            .any(|note| note.contains("Renamed by its owner"))
    );

    // Two workspaces: a roster that names a seller of each is refused, and writes nothing.
    let elsewhere = fixture();
    elsewhere.import(&state, false).await;
    let mut mixed = fixture();
    mixed.roster["sellers"][0] = fx.roster["sellers"][0].clone();
    mixed.roster["sellers"][1] = elsewhere.roster["sellers"][1].clone();
    mixed.roster["sellers"]
        .as_array_mut()
        .expect("sellers")
        .truncate(2);
    let refused = run::import(
        &state,
        &mixed.parsed(),
        &mixed.options(false),
        &mixed.pictures,
    )
    .await
    .expect_err("sellers of two workspaces");
    assert!(refused.contains("belong to 2 workspaces"), "{refused}");
    assert!(
        refused.contains(&fx.human) && refused.contains(&elsewhere.agent),
        "{refused}"
    );
    assert!(refused.contains("Nothing was written"), "{refused}");
    let owner: i64 = sqlx::query_scalar("SELECT count(*)::BIGINT FROM account WHERE email = $1")
        .bind(&mixed.owner_email)
        .fetch_one(pool)
        .await
        .expect("count");
    assert_eq!(owner, 0, "refused before the owner's account was created");
}

/// A suspended owner is refused before anything is written, and named without their address.
#[tokio::test]
async fn a_suspended_owner_is_refused_and_nothing_is_written() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool");
    let fx = fixture();
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    let (owner, _) = ever_now_auth::find_or_create_account(&mut tx, &fx.owner_email)
        .await
        .expect("the owner");
    sqlx::query("UPDATE account SET suspended_at = now() WHERE id = $1")
        .bind(&owner.id)
        .execute(&mut *tx)
        .await
        .expect("suspend");
    tx.commit().await.expect("commit");
    drop(conn);

    for dry_run in [true, false] {
        let refused = run::import(&state, &fx.parsed(), &fx.options(dry_run), &fx.pictures)
            .await
            .expect_err("a suspended owner");
        assert!(refused.contains("suspended"), "{refused}");
        assert!(
            refused.contains(&owner.id) && refused.contains("o***@example.test"),
            "{refused}"
        );
        assert!(!refused.contains(&fx.owner_email), "{refused}");
    }
    let workspaces: i64 =
        sqlx::query_scalar("SELECT count(*)::BIGINT FROM workspace WHERE owner_account_id = $1")
            .bind(&owner.id)
            .fetch_one(pool)
            .await
            .expect("count");
    assert_eq!(workspaces, 0);
    // The control: lifted, the same run provisions.
    sqlx::query("UPDATE account SET suspended_at = NULL WHERE id = $1")
        .bind(&owner.id)
        .execute(pool)
        .await
        .expect("lift");
    let report = fx.import(&state, false).await;
    assert_eq!(report.owner, Step::Unchanged, "the account was there");
    assert_eq!(report.workspace, Step::Create);
}

/// One import of a roster at a time: while another holds the roster's lock a run is refused, and
/// it runs once the lock is free.
#[tokio::test]
async fn a_second_import_of_the_same_roster_at_once_is_refused() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool");
    let fx = fixture();
    let key = format!(
        "roster-import:{}",
        fx.roster["roster"].as_str().expect("a name")
    );
    // The other import, as far as the database can tell: its lock, on its own connection.
    let mut other = pool.acquire().await.expect("a connection");
    let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock(hashtextextended($1, 0))")
        .bind(&key)
        .fetch_one(&mut *other)
        .await
        .expect("the lock");
    assert!(locked);

    let refused = run::import(&state, &fx.parsed(), &fx.options(false), &fx.pictures)
        .await
        .expect_err("a second import at once");
    assert!(refused.contains("another import"), "{refused}");
    let owner: i64 = sqlx::query_scalar("SELECT count(*)::BIGINT FROM account WHERE email = $1")
        .bind(&fx.owner_email)
        .fetch_one(pool)
        .await
        .expect("count");
    assert_eq!(owner, 0, "the refused run wrote nothing");
    // A roster of another name is not behind that lock.
    let unrelated = fixture();
    unrelated.import(&state, false).await;

    sqlx::query("SELECT pg_advisory_unlock(hashtextextended($1, 0))")
        .bind(&key)
        .execute(&mut *other)
        .await
        .expect("release");
    drop(other);
    // The control, and the proof that a finished run released its own lock: twice in a row.
    assert_eq!(fx.import(&state, false).await.problems(), 0);
    assert_eq!(fx.import(&state, false).await.changes(), 0);
}

/// A picture is written once, and a write that stopped half way is finished rather than believed.
#[tokio::test]
async fn a_picture_is_not_stored_again_and_a_half_written_one_is_finished() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool");
    let fx = fixture();
    fx.import(&state, false).await;
    let version_of = |handle: &str| {
        let handle = handle.to_owned();
        async move {
            let version: i64 =
                sqlx::query_scalar("SELECT version FROM p_profiles.profile WHERE handle = $1")
                    .bind(handle)
                    .fetch_one(pool)
                    .await
                    .expect("the card");
            version
        }
    };
    let digest: Option<String> = sqlx::query_scalar(
        "SELECT detail->>'sha256' FROM workspace_audit WHERE action = 'avatar.write'
          AND target = (SELECT id FROM account WHERE handle = $1)",
    )
    .bind(&fx.human)
    .fetch_one(pool)
    .await
    .expect("the picture's audit row");
    assert_eq!(
        digest.map(|hex| hex.len()),
        Some(64),
        "the write records what it stored"
    );

    // The source serves another encoding of the same picture (a resizer's output is not stable).
    // Different bytes, same picture: not stored again, and the cache key does not move.
    let stored_version = version_of(&fx.human).await;
    fx.pictures.set(&avatar(&fx.human), OTHER_PNG);
    fx.pictures.same.store(true, Ordering::SeqCst);
    let reencoded = fx.import(&state, false).await;
    assert_eq!(
        step(&reencoded, &fx.human).avatar,
        Step::Unchanged,
        "{}",
        reencoded.render()
    );
    assert_eq!(version_of(&fx.human).await, stored_version);
    let (_, _, bytes) = get(&state, &format!("/v1/avatars/{}", fx.human)).await;
    assert_eq!(
        bytes, PNG,
        "the stored picture is the one from the first run"
    );
    // The control: a different picture is stored.
    fx.pictures.same.store(false, Ordering::SeqCst);
    let replaced = fx.import(&state, false).await;
    assert_eq!(
        step(&replaced, &fx.human).avatar,
        Step::Update(vec!["picture".to_owned()])
    );
    assert!(version_of(&fx.human).await > stored_version);

    // A write that stopped between the store and the database: the object is the new bytes and
    // no committed write says so. Bytes alone would call that unchanged, and the card's version —
    // the picture's cache key — would never move.
    let key: String =
        sqlx::query_scalar("SELECT avatar_key FROM p_profiles.profile WHERE handle = $1")
            .bind(&fx.agent)
            .fetch_one(pool)
            .await
            .expect("the agent's picture");
    state
        .storage
        .as_ref()
        .expect("a store")
        .put(
            &ever_now_storage_api::ObjectKey::new(key).expect("a key"),
            OTHER_PNG,
            &ever_now_api::avatars::AVATAR_POLICY,
        )
        .await
        .expect("the object arrives");
    fx.pictures.set(&avatar(&fx.agent), OTHER_PNG);
    let agent_version = version_of(&fx.agent).await;
    let finished = fx.import(&state, false).await;
    assert_eq!(
        step(&finished, &fx.agent).avatar,
        Step::Update(vec!["picture record".to_owned()]),
        "{}",
        finished.render()
    );
    assert!(
        version_of(&fx.agent).await > agent_version,
        "the cache key moved with the bytes"
    );
    // And then it is done.
    let settled = fx.import(&state, false).await;
    assert_eq!(step(&settled, &fx.agent).avatar, Step::Unchanged);
    assert_eq!(settled.changes(), 0, "{}", settled.render());
}

/// A state like `state` whose screen cannot answer: the gateway refuses every call, as it does
/// when its account is out of credit. Every submission is held, `unavailable` (D85, fail-closed).
fn unanswering(state: &AppState) -> AppState {
    state.clone().with_screen(
        Some(Arc::new(FixedScreen::new(Verdict::Unavailable {
            class: ever_now_moderation_api::FailureClass::Http4xx,
        }))),
        Some("test-policy".to_owned()),
    )
}

const NOTE: &str = "A. Reviewer: the test roster, read line by line";

impl Fixture {
    fn approving(&self, dry_run: bool) -> Options {
        let mut options = self.options(dry_run);
        options.staff_approve = Some(NOTE.to_owned());
        options
    }
}

/// The screen cannot answer and holds every name — and the roster is one staff have read. With
/// `--staff-approve` the import decides, as staff, exactly the reviews that are about the roster's
/// own bytes: the names an earlier run left waiting are DECIDED, not filed again; the accounts and
/// cards they unblock are written in the same run, and their lines approved in turn; each decision
/// is on the workspace's audit log with the note; and a second run finds nothing to do.
#[tokio::test]
async fn staff_approval_lists_a_roster_the_screen_cannot_answer_for() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool");
    let down = unanswering(&state);
    let fx = fixture();

    // Run 1, without the flag: nothing changes about the rule — the screen runs, fail-closed.
    let held = fx.import(&down, false).await;
    for handle in fx.handles() {
        assert!(
            matches!(&step(&held, &handle).account, Step::Skipped(why) if why.contains("held for review")),
            "{held:?}"
        );
    }
    assert_eq!(held.approved(), 0);
    let names = open_reviews(&state, &fx.handles(), Some("handle")).await;
    assert_eq!(names.len(), 3, "three names wait for staff");

    // The dry run says what would be approved, and decides nothing.
    let before = snapshot(&state, &fx).await;
    let dry = run::import(&down, &fx.parsed(), &fx.approving(true), &fx.pictures)
        .await
        .expect("a dry run");
    for handle in fx.handles() {
        assert_eq!(step(&dry, &handle).approved, ["handle"], "{handle}");
    }
    assert!(
        dry.render().contains("would be approved by staff: handle"),
        "{}",
        dry.render()
    );
    assert_eq!(
        snapshot(&state, &fx).await,
        before,
        "a dry run decides nothing"
    );
    assert_eq!(
        open_reviews(&state, &fx.handles(), Some("handle")).await,
        names
    );

    // The approving run.
    let listed = run::import(&down, &fx.parsed(), &fx.approving(false), &fx.pictures)
        .await
        .expect("an approving run");
    assert!(listed.is_complete(), "{}", listed.render());
    assert_eq!(listed.staff_approval.as_deref(), Some(NOTE));
    for handle in fx.handles() {
        let seller = step(&listed, &handle);
        assert_eq!(
            seller.account,
            Step::Create,
            "{handle}: {}",
            listed.render()
        );
        assert_eq!(seller.profile, Step::Create, "{handle}");
        assert_eq!(seller.listing, Step::Create, "{handle}");
        assert!(seller.approved.contains(&"handle".to_owned()), "{seller:?}");
        assert!(seller.approved.contains(&"bio".to_owned()), "{seller:?}");
        assert!(seller.held.is_empty() && seller.held_unchanged.is_empty());
        assert_eq!(
            seller.selling,
            Some(false),
            "listed, and paused by the rule"
        );
    }
    assert!(
        listed.render().contains("approved by staff: handle"),
        "{}",
        listed.render()
    );
    // Listed for real: the public projection says what the roster says, every line of it.
    let human = public(&state, &fx.human).await;
    assert_eq!(human["display_name"], "Mara L.");
    assert_eq!(human["tagline"], "Full Stack Engineer");
    assert_eq!(human["bio"], "Lead full-stack engineer based in Bulgaria.");
    assert_eq!(human["skills"], json!(["JavaScript", "Node.js"]));
    assert_eq!(human["links"].as_array().map(Vec::len), Some(2), "{human}");
    let agent = public(&state, &fx.agent).await;
    assert_eq!(agent["model_info"], "Claude Code");
    assert_eq!(
        agent["experience_summary"],
        "Operated by Mara L. Good at: Figma-to-code."
    );
    let team = public(&state, &fx.team).await;
    assert_eq!(team["members"].as_array().map(Vec::len), Some(2), "{team}");

    // The names run 1 left waiting were decided — the same three reviews, no copies.
    let decided: Vec<(String, String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT s.id, s.state, r.decided_by, r.reason
           FROM p_moderation.submission s JOIN p_moderation.review r ON r.submission_id = s.id
          WHERE s.surface = 'handle' AND s.subject_id = ANY($1) ORDER BY s.id",
    )
    .bind(fx.handles())
    .fetch_all(pool)
    .await
    .expect("the name reviews");
    assert_eq!(
        decided.iter().map(|row| row.0.clone()).collect::<Vec<_>>(),
        names,
        "exactly the reviews that were open, and no new one"
    );
    for (_, state, decided_by, reason) in &decided {
        assert_eq!(state, "approved");
        assert_eq!(decided_by.as_deref(), Some(run::ACTOR));
        assert_eq!(
            reason.as_deref(),
            Some(NOTE),
            "the note is the decision's reason"
        );
    }
    // Nothing about these sellers is waiting any more.
    assert!(open_reviews(&state, &fx.handles(), None).await.is_empty());

    // Every decision is on the workspace's audit log, as staff's, with the note and not the words.
    let audit: Vec<(String, String, Value)> = sqlx::query_as(
        "SELECT actor_kind, actor_id, detail FROM workspace_audit
          WHERE workspace_id = $1 AND action = 'moderation.approve' ORDER BY id",
    )
    .bind(listed.workspace_id.as_deref().expect("a workspace"))
    .fetch_all(pool)
    .await
    .expect("the audit rows");
    assert_eq!(audit.len(), listed.approved(), "one row per decision");
    assert!(audit.len() > 3, "names and card lines: {}", audit.len());
    for (kind, actor, detail) in &audit {
        assert_eq!((kind.as_str(), actor.as_str()), ("staff", run::ACTOR));
        assert_eq!(detail["approve"], true);
        assert_eq!(detail["reason"], NOTE);
        assert!(detail["surface"].is_string() && detail["published"].is_boolean());
        assert!(
            !detail.to_string().contains("Bulgaria"),
            "the audit row names the decision, never the content: {detail}"
        );
    }
    let on = |surface: &str| {
        audit
            .iter()
            .filter(|(_, _, detail)| detail["surface"] == surface)
            .map(|(_, _, detail)| detail["published"] == true)
            .collect::<Vec<_>>()
    };
    let names_approved = on("handle");
    assert!(
        names_approved.len() >= 3 && names_approved.iter().all(|published| !published),
        "a name is created, not published: {names_approved:?}"
    );
    assert_eq!(
        on("profile.bio"),
        [true, true, true],
        "a card's line is published"
    );

    // A second approving run is a no-op, row for row.
    let before = snapshot(&state, &fx).await;
    let again = run::import(&down, &fx.parsed(), &fx.approving(false), &fx.pictures)
        .await
        .expect("a second approving run");
    assert_eq!(again.changes(), 0, "{}", again.render());
    assert_eq!(again.approved(), 0, "{}", again.render());
    assert!(again.is_complete());
    assert_eq!(snapshot(&state, &fx).await, before);
}

/// What staff approval does NOT do: approve a line the screen rejected (a prohibited category is
/// a judgement, overturned by a person with the content in front of them), approve a line a person
/// rejected, touch an open review about other words, or run without saying who approved.
#[tokio::test]
async fn staff_approval_leaves_what_was_rejected_and_what_is_not_the_rosters() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool");

    // ── the flag without its note ──
    let fx = fixture();
    for note in ["", "  ", "ok"] {
        let mut options = fx.options(false);
        options.staff_approve = Some(note.to_owned());
        let refused = run::import(&state, &fx.parsed(), &options, &fx.pictures)
            .await
            .expect_err("staff approval with no account of who approved");
        assert!(refused.contains("--approved-by"), "{refused}");
        assert!(refused.contains("Nothing was read or written"), "{refused}");
    }
    let owner: i64 = sqlx::query_scalar("SELECT count(*)::BIGINT FROM account WHERE email = $1")
        .bind(&fx.owner_email)
        .fetch_one(pool)
        .await
        .expect("count");
    assert_eq!(owner, 0);

    // ── the screen REJECTS: the flag approves nothing ──
    let rejecting = state.clone().with_screen(
        Some(Arc::new(FixedScreen::new(Verdict::Fail {
            categories: Vec::new(),
        }))),
        Some("test-policy".to_owned()),
    );
    let refused = run::import(&rejecting, &fx.parsed(), &fx.approving(false), &fx.pictures)
        .await
        .expect("a run the screen rejects");
    assert_eq!(refused.approved(), 0, "{}", refused.render());
    assert!(!refused.is_complete());
    for handle in fx.handles() {
        let seller = step(&refused, &handle);
        assert!(matches!(seller.account, Step::Skipped(_)), "{seller:?}");
        assert_eq!(seller.screen_rejected, ["handle"], "{seller:?}");
    }
    assert!(
        refused
            .render()
            .contains("REJECTED by the screen, not approved: handle"),
        "{}",
        refused.render()
    );
    let accounts: i64 =
        sqlx::query_scalar("SELECT count(*)::BIGINT FROM account WHERE handle = ANY($1)")
            .bind(fx.handles())
            .fetch_one(pool)
            .await
            .expect("count");
    assert_eq!(accounts, 0, "a name the screen rejected is not an account");
    assert_eq!(
        open_reviews(&state, &fx.handles(), Some("handle"))
            .await
            .len(),
        3,
        "and it still waits for a person"
    );
    // The control: the same flag, on names the screen merely could not judge, lists them (the
    // test above). Here: a person approves in the console's stead, and the roster is listed.
    staff_decide(
        &state,
        &open_reviews(&state, &fx.names(), Some("handle")).await,
        true,
    )
    .await;
    let listed = fx.import(&state, false).await;
    assert!(listed.is_complete(), "{}", listed.render());

    // ── a person rejected a line: the flag does not bring it back ──
    let mut edited = Fixture {
        roster: fx.roster.clone(),
        human: fx.human.clone(),
        agent: fx.agent.clone(),
        team: fx.team.clone(),
        owner_email: fx.owner_email.clone(),
        page: fx.page.clone(),
        pictures: Pictures::default(),
    };
    edited.pictures.set(&avatar(&fx.human), PNG);
    edited.pictures.set(&avatar(&fx.agent), PNG);
    edited.roster["sellers"][0]["bio"] = json!("A line a reviewer will say no to.");
    edited.import(&holding(&state), false).await;
    let bio = open_reviews(&state, std::slice::from_ref(&fx.human), Some("profile.bio")).await;
    assert_eq!(bio.len(), 1);
    staff_decide(&state, &bio, false).await;
    let after_no = run::import(
        &state,
        &edited.parsed(),
        &edited.approving(false),
        &edited.pictures,
    )
    .await
    .expect("an approving run after a rejection");
    assert_eq!(after_no.approved(), 0, "{}", after_no.render());
    assert_eq!(step(&after_no, &fx.human).rejected, ["bio"]);
    assert_eq!(
        public(&state, &fx.human).await["bio"],
        "Lead full-stack engineer based in Bulgaria.",
        "the rejected line is not live"
    );

    // ── an open review about OTHER words: left alone, and said so ──
    edited.roster["sellers"][0]["bio"] = json!("Words that are not in the roster staff read.");
    edited.import(&holding(&state), false).await;
    let other = open_reviews(&state, std::slice::from_ref(&fx.human), Some("profile.bio")).await;
    assert_eq!(other.len(), 1, "somebody's other words wait for staff");
    // The roster staff read is the original one; it is what the approving run is given.
    let untouched = run::import(&state, &fx.parsed(), &fx.approving(false), &fx.pictures)
        .await
        .expect("an approving run beside another review");
    assert_eq!(untouched.approved(), 0, "{}", untouched.render());
    assert_eq!(step(&untouched, &fx.human).held_elsewhere, ["profile.bio"]);
    assert!(
        untouched
            .render()
            .contains("held, not this run's to decide: profile.bio"),
        "{}",
        untouched.render()
    );
    assert_eq!(
        open_reviews(&state, std::slice::from_ref(&fx.human), Some("profile.bio")).await,
        other,
        "still open, still the same review"
    );
    assert_eq!(
        public(&state, &fx.human).await["bio"],
        "Lead full-stack engineer based in Bulgaria."
    );
}

/// Under an outage a re-run is a no-op too. The screen cannot answer, every line the roster
/// changed is held `unavailable`, and a second run of the same file asks the screen again — that
/// is how an outage hold gets judged once the screen is back — but while it still cannot answer it
/// files nothing: the same reviews with their first deadlines, no superseded copies, no version,
/// no audit row. The report says `held, unchanged`, and this time it is true.
#[tokio::test]
async fn a_rerun_under_an_outage_files_nothing_new() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool");
    let down = unanswering(&state);
    let reviews = |subjects: Vec<String>| async move {
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT id, state FROM p_moderation.submission
              WHERE subject_id = ANY($1) OR subject_owner = ANY($1) ORDER BY id",
        )
        .bind(subjects)
        .fetch_all(pool)
        .await
        .expect("the reviews");
        rows
    };

    // ── names: nothing exists yet, and the screen cannot answer ──
    let fresh = fixture();
    let first = fresh.import(&down, false).await;
    for handle in fresh.handles() {
        assert_eq!(step(&first, &handle).held, ["handle"], "{}", first.render());
    }
    let filed = reviews(fresh.handles()).await;
    assert_eq!(filed.len(), 3, "one review per name");
    let before = snapshot(&state, &fresh).await;
    for _ in 0..2 {
        let again = fresh.import(&down, false).await;
        for handle in fresh.handles() {
            let seller = step(&again, &handle);
            assert!(seller.held.is_empty(), "nothing new was filed: {seller:?}");
            assert_eq!(seller.held_unchanged, ["handle"], "{seller:?}");
        }
        assert_eq!(
            reviews(fresh.handles()).await,
            filed,
            "the same three reviews, each still open: no superseded copy"
        );
        assert_eq!(snapshot(&state, &fresh).await, before);
    }

    // ── card lines: a bio and a link's label change while the screen is down ──
    let mut fx = fixture();
    fx.import(&state, false).await;
    fx.roster["sellers"][0]["bio"] = json!("A new line about this person.");
    fx.roster["sellers"][0]["links"][0]["label"] = json!("Ever Tech, the agency");
    let held = fx.import(&down, false).await;
    assert_eq!(
        step(&held, &fx.human).held,
        ["bio", "link label of https://ever.tech"],
        "{}",
        held.render()
    );
    let filed = reviews(vec![fx.human.clone()]).await;
    let before = snapshot(&state, &fx).await;
    for _ in 0..2 {
        let again = fx.import(&down, false).await;
        let human = step(&again, &fx.human);
        assert_eq!(human.profile, Step::Unchanged, "{}", again.render());
        assert!(human.held.is_empty(), "nothing new was filed: {human:?}");
        assert_eq!(
            human.held_unchanged,
            ["bio", "link label of https://ever.tech"]
        );
        assert_eq!(again.changes(), 0, "{}", again.render());
        assert_eq!(
            reviews(vec![fx.human.clone()]).await,
            filed,
            "no review was superseded and none was added"
        );
        assert_eq!(snapshot(&state, &fx).await, before, "row for row");
    }

    // The control, and the reason an outage hold is asked again at all: the screen comes back,
    // and the very same run publishes both lines with nobody approving anything.
    let back = fx.import(&state, false).await;
    assert!(back.is_complete(), "{}", back.render());
    let card = public(&state, &fx.human).await;
    assert_eq!(card["bio"], "A new line about this person.");
    assert_eq!(card["links"][0]["label"], "Ever Tech, the agency");
}

/// Files one review the way a route outside the import does (the website's claim, the console's
/// save): through the store's own write, with the verdict the screen gave. Returns its id.
async fn someone_files(
    state: &AppState,
    submission: &ever_now_plugin_moderation_ai::store::NewSubmission,
    verdict: &Verdict,
) -> String {
    let mut conn = state
        .pool
        .as_ref()
        .expect("a pool")
        .acquire()
        .await
        .expect("a connection");
    ever_now_plugin_moderation_ai::store::record(
        &mut conn,
        submission,
        verdict,
        &ever_now_plugin_moderation_ai::store::ScreenMeta::unscreened("test-policy"),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("a review")
    .submission_id
}

const OUTAGE: Verdict = Verdict::Unavailable {
    class: ever_now_moderation_api::FailureClass::Http4xx,
};

/// Staff approval decides nothing for a seller the run has just refused to write. A handle held
/// by an account outside the workspace is skipped — and that account's own open review, though
/// its words are the roster's to the byte, is somebody else's content: it stays open, it is not
/// published on their card, and no audit row for it lands in a workspace that does not own it.
/// The same for an account of this workspace that staff suspended.
#[tokio::test]
async fn staff_approval_decides_nothing_for_a_seller_the_run_refused() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool");
    let fx = fixture();
    let agent_bio = fx.roster["sellers"][1]["bio"]
        .as_str()
        .expect("a bio")
        .to_owned();

    // ── a stranger holds the agent's handle, and their card waits with the roster's own words ──
    let stranger = format!("{}@example.test", unique("stranger"));
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    let (account, _) = ever_now_auth::find_or_create_account(&mut tx, &stranger)
        .await
        .expect("a stranger");
    ever_now_auth::claim_handle(&mut tx, &account.id, &fx.agent)
        .await
        .expect("the stranger's handle");
    tx.commit().await.expect("commit");
    drop(conn);
    let session = session_of(&state, &stranger).await;
    let (status, _, bytes) = send(
        &holding(&state),
        as_session(
            &session,
            "PUT",
            "/v1/my/profile",
            Some(&json!({"kind": "agent", "display_name": "Somebody Else", "bio": agent_bio})),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let theirs = open_reviews(&state, std::slice::from_ref(&fx.agent), Some("profile.bio")).await;
    assert_eq!(theirs.len(), 1, "the stranger's bio waits for staff");

    let report = run::import(&state, &fx.parsed(), &fx.approving(false), &fx.pictures)
        .await
        .expect("an approving run");
    let refused = step(&report, &fx.agent);
    assert!(
        matches!(&refused.account, Step::Skipped(why) if why.contains("outside this workspace")),
        "{refused:?}"
    );
    assert!(refused.approved.is_empty(), "{refused:?}");
    assert_eq!(
        open_reviews(&state, std::slice::from_ref(&fx.agent), Some("profile.bio")).await,
        theirs,
        "their review is still theirs, and still open"
    );
    assert!(
        public(&state, &fx.agent).await["bio"].is_null(),
        "nothing was published on somebody else's card"
    );
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*)::BIGINT FROM workspace_audit
          WHERE action = 'moderation.approve' AND target = ANY($1)",
    )
    .bind(&theirs)
    .fetch_one(pool)
    .await
    .expect("count");
    assert_eq!(audited, 0, "and no workspace's log claims the decision");
    // The control: the rows the run did write were this workspace's, and were listed.
    assert_eq!(step(&report, &fx.human).account, Step::Create);

    // ── an account of this workspace that staff suspended ──
    let mut edited = fixture();
    edited.import(&state, false).await;
    edited.roster["sellers"][0]["bio"] = json!("A line the screen will not commit on.");
    edited.import(&holding(&state), false).await;
    let waiting = open_reviews(&state, std::slice::from_ref(&edited.human), None).await;
    assert_eq!(waiting.len(), 1);
    sqlx::query("UPDATE account SET suspended_at = now() WHERE handle = $1")
        .bind(&edited.human)
        .execute(pool)
        .await
        .expect("suspend");
    let suspended = run::import(
        &state,
        &edited.parsed(),
        &edited.approving(false),
        &edited.pictures,
    )
    .await
    .expect("an approving run beside a suspension");
    let row = step(&suspended, &edited.human);
    assert!(
        matches!(&row.account, Step::Skipped(why) if why.contains("suspended")),
        "{row:?}"
    );
    assert!(row.approved.is_empty(), "{row:?}");
    assert_eq!(
        open_reviews(&state, std::slice::from_ref(&edited.human), None).await,
        waiting,
        "a suspended account's review is left to a person"
    );
    // The control: lifted, the same run approves it, and the line is live.
    sqlx::query("UPDATE account SET suspended_at = NULL WHERE handle = $1")
        .bind(&edited.human)
        .execute(pool)
        .await
        .expect("lift");
    let lifted = run::import(
        &state,
        &edited.parsed(),
        &edited.approving(false),
        &edited.pictures,
    )
    .await
    .expect("an approving run");
    assert_eq!(step(&lifted, &edited.human).approved, ["bio"]);
    assert_eq!(
        public(&state, &edited.human).await["bio"],
        "A line the screen will not commit on."
    );
}

/// One name in common does not make another provider's workspace this roster's. A workspace is
/// adopted when the owner the run names owns it, or when the accounts it shares with the roster
/// were created by this roster; a roster that merely lists a handle some other workspace owns is
/// refused, the workspace named, with nothing written into it.
#[tokio::test]
async fn one_shared_handle_does_not_adopt_another_providers_workspace() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool");
    let theirs = fixture();
    let first = theirs.import(&state, false).await;
    let their_workspace = first.workspace_id.clone().expect("a workspace");
    owner_accepts(&state, &theirs, &their_workspace).await;
    let accounts_in = |workspace: String| async move {
        // Seller accounts: the page's own account (spec 046) is the workspace's, not a seller.
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*)::BIGINT FROM account a
               JOIN workspace_account_request r ON r.account_id = a.id
              WHERE a.workspace_id = $1",
        )
        .bind(workspace)
        .fetch_one(pool)
        .await
        .expect("count");
        count
    };
    assert_eq!(accounts_in(their_workspace.clone()).await, 3);

    // Another roster, another owner — and one of its three handles is one of theirs.
    let mut colliding = fixture();
    colliding.roster["sellers"][0] = theirs.roster["sellers"][0].clone();
    let refused = run::import(
        &state,
        &colliding.parsed(),
        &colliding.options(false),
        &colliding.pictures,
    )
    .await
    .expect_err("a roster that shares one name with another provider's workspace");
    assert!(
        refused.contains("is not this roster's workspace"),
        "{refused}"
    );
    assert!(
        refused.contains(&their_workspace) && refused.contains(&theirs.human),
        "the workspace and the name are both said: {refused}"
    );
    assert!(refused.contains("Nothing was written"), "{refused}");
    assert_eq!(
        accounts_in(their_workspace.clone()).await,
        3,
        "none of the other roster's sellers was written into their workspace"
    );
    let stray: i64 = sqlx::query_scalar("SELECT count(*)::BIGINT FROM account WHERE email = $1")
        .bind(&colliding.owner_email)
        .fetch_one(pool)
        .await
        .expect("count");
    assert_eq!(stray, 0, "refused before the owner's account was created");
    // A dry run refuses the same way.
    assert!(
        run::import(
            &state,
            &colliding.parsed(),
            &colliding.options(true),
            &colliding.pictures
        )
        .await
        .is_err()
    );

    // The control: the workspace's OWN owner runs that very file, and it is theirs to extend —
    // with every new listing created paused, although their terms are accepted.
    let mut options = colliding.options(false);
    options.owner_email.clone_from(&theirs.owner_email);
    let adopted = run::import(&state, &colliding.parsed(), &options, &colliding.pictures)
        .await
        .expect("the owner's own second roster");
    assert_eq!(
        adopted.workspace_id.as_deref(),
        Some(their_workspace.as_str())
    );
    assert_eq!(accounts_in(their_workspace).await, 5);
    assert_eq!(step(&adopted, &colliding.agent).listing, Step::Create);
    assert_eq!(
        step(&adopted, &colliding.agent).selling,
        Some(false),
        "a listing the import creates is created paused, accepted terms or not"
    );
}

/// Staff approval is an allow-list: it decides a line nobody judged (the screen could not answer,
/// or would not say and named nothing) and leaves every line the screen judged. With a screen that
/// answers, a line held for an outage is asked about again first, so the flag approves nothing
/// the screen would have something to say about.
#[tokio::test]
async fn staff_approval_approves_only_what_nobody_judged() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool");
    let accounts = |handles: Vec<String>| async move {
        let count: i64 =
            sqlx::query_scalar("SELECT count(*)::BIGINT FROM account WHERE handle = ANY($1)")
                .bind(handles)
                .fetch_one(pool)
                .await
                .expect("count");
        count
    };

    // ── `unsure` that NAMES a category is a judgement: not approved ──
    let named = state.clone().with_screen(
        Some(Arc::new(FixedScreen::new(Verdict::Unsure {
            categories: vec![ever_now_moderation_api::Category::ALL[0]],
        }))),
        Some("test-policy".to_owned()),
    );
    let fx = fixture();
    let report = run::import(&named, &fx.parsed(), &fx.approving(false), &fx.pictures)
        .await
        .expect("a run the screen has doubts about");
    assert_eq!(report.approved(), 0, "{}", report.render());
    for handle in fx.handles() {
        assert_eq!(step(&report, &handle).screen_rejected, ["handle"]);
    }
    assert_eq!(accounts(fx.handles()).await, 0);

    // ── held for an outage, and then the screen is back and says NO: asked again, not approved ──
    let down = unanswering(&state);
    let rejecting = state.clone().with_screen(
        Some(Arc::new(FixedScreen::new(Verdict::Fail {
            categories: Vec::new(),
        }))),
        Some("test-policy".to_owned()),
    );
    let fx = fixture();
    fx.import(&down, false).await;
    let report = run::import(&rejecting, &fx.parsed(), &fx.approving(false), &fx.pictures)
        .await
        .expect("an approving run with a screen that answers");
    assert_eq!(
        report.approved(),
        0,
        "the screen was asked first, and it said no: {}",
        report.render()
    );
    assert_eq!(accounts(fx.handles()).await, 0);
    for handle in fx.handles() {
        assert_eq!(step(&report, &handle).screen_rejected, ["handle"]);
    }
    // ── the control: held for an outage, the screen is back and says yes — nothing to approve ──
    let fx = fixture();
    fx.import(&down, false).await;
    let report = run::import(&state, &fx.parsed(), &fx.approving(false), &fx.pictures)
        .await
        .expect("an approving run with a screen that passes");
    assert_eq!(
        report.approved(),
        0,
        "the screen cleared them itself: {}",
        report.render()
    );
    assert!(report.is_complete(), "{}", report.render());
    assert_eq!(accounts(fx.handles()).await, 3);

    // ── a line the screen once REJECTED does not become approvable because a later submission
    //    of the same words, made while the screen was down, superseded the rejection ──
    let mut fx = fixture();
    fx.import(&state, false).await;
    let bio = "A line the screen rejects.";
    fx.roster["sellers"][0]["bio"] = json!(bio);
    fx.import(&rejecting, false).await;
    let submission = ever_now_plugin_moderation_ai::store::NewSubmission::new(
        ever_now_moderation_api::Surface::ProfileBio,
        "handle",
        &fx.human,
        bio,
    )
    .owned_by(&fx.human);
    // The console's save of the same words, during the outage: it supersedes the rejected one.
    let resubmitted = someone_files(&state, &submission, &OUTAGE).await;
    assert_eq!(
        open_reviews(&state, std::slice::from_ref(&fx.human), None).await,
        std::slice::from_ref(&resubmitted),
        "the open review is now an `unavailable` one"
    );
    let report = run::import(&down, &fx.parsed(), &fx.approving(false), &fx.pictures)
        .await
        .expect("an approving run under the outage");
    assert_eq!(report.approved(), 0, "{}", report.render());
    assert_eq!(step(&report, &fx.human).screen_rejected, ["bio"]);
    assert_ne!(public(&state, &fx.human).await["bio"], bio);
    assert_eq!(
        open_reviews(&state, std::slice::from_ref(&fx.human), None).await,
        [resubmitted],
        "still open, for a person"
    );

    // ── a name somebody ELSE asked for is theirs: left open, not taken ──
    let fx = fixture();
    let their_claim = someone_files(
        &state,
        &ever_now_plugin_moderation_ai::store::NewSubmission::new(
            ever_now_moderation_api::Surface::Handle,
            "handle",
            &fx.human,
            &fx.human,
        ),
        &OUTAGE,
    )
    .await;
    let report = run::import(&down, &fx.parsed(), &fx.approving(false), &fx.pictures)
        .await
        .expect("an approving run beside somebody's claim");
    let row = step(&report, &fx.human);
    assert!(matches!(row.account, Step::Skipped(_)), "{row:?}");
    assert!(row.approved.is_empty(), "{row:?}");
    assert!(
        row.held_elsewhere
            .iter()
            .any(|line| line.contains("somebody else filed")),
        "{row:?}"
    );
    assert_eq!(
        open_reviews(&state, std::slice::from_ref(&fx.human), Some("handle")).await,
        [their_claim],
        "their claim is still open, and still theirs"
    );
    assert_eq!(accounts(vec![fx.human.clone()]).await, 0);
    // The control: the two names nobody else asked for were approved and created.
    assert_eq!(accounts(fx.handles()).await, 2);
}

/// The approval's audit row says which file staff read, and the note may not carry an address.
#[tokio::test]
async fn an_approval_names_the_roster_it_was_made_from_and_no_address() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = fixture();
    for note in ["reviewer@example.test read it", "A. Reviewer <a@b.test>"] {
        let mut options = fx.options(false);
        options.staff_approve = Some(note.to_owned());
        let refused = run::import(&state, &fx.parsed(), &options, &fx.pictures)
            .await
            .expect_err("a note with an address in it");
        assert!(refused.contains("e-mail address"), "{refused}");
        assert!(refused.contains("Nothing was read or written"), "{refused}");
    }
    let report = run::import(
        &unanswering(&state),
        &fx.parsed(),
        &fx.approving(false),
        &fx.pictures,
    )
    .await
    .expect("an approving run");
    assert!(report.approved() > 0, "{}", report.render());
    let details: Vec<Value> = sqlx::query_scalar(
        "SELECT detail FROM workspace_audit WHERE workspace_id = $1 AND action = 'moderation.approve'",
    )
    .bind(report.workspace_id.as_deref().expect("a workspace"))
    .fetch_all(state.pool.as_ref().expect("a pool"))
    .await
    .expect("the audit rows");
    assert_eq!(details.len(), report.approved());
    for detail in details {
        assert_eq!(detail["roster"], fx.roster["roster"], "{detail}");
        assert_eq!(detail["roster_sha256"], "test-digest", "{detail}");
        assert_eq!(detail["reason"], NOTE);
    }
}

/// A paused listing prepares no checkout: the intent lane refuses it at the quote, before any
/// payment exists, and so there is no checkout the hosted page could take over. (The direct lane
/// is in the pause test above; the hosted page for a checkout prepared BEFORE a pause is in
/// `crates/integration-tests/tests/fixed_price_checkout.rs`.)
#[tokio::test]
async fn a_paused_listing_prepares_no_checkout() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool");
    let fx = fixture();
    let first = fx.import(&state, false).await;
    let workspace_id = first.workspace_id.clone().expect("a workspace");
    let buyer = format!("{}@example.test", unique("buyer"));
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    ever_now_auth::find_or_create_account(&mut tx, &buyer)
        .await
        .expect("a buyer");
    tx.commit().await.expect("commit");
    drop(conn);
    let session = session_of(&state, &buyer).await;
    let intent = || {
        json!({
            "kind": "purchase", "seller": fx.human, "offer": "block",
            "idempotency_key": unique("intent"),
            "accept": {
                "tos": ever_now_checkout::LEGAL_VERSIONS.tos,
                "privacy": ever_now_checkout::LEGAL_VERSIONS.privacy,
            },
        })
    };
    let prepared = || async {
        let count: i64 =
            sqlx::query_scalar("SELECT count(*)::BIGINT FROM checkout_intent WHERE seller = $1")
                .bind(&fx.human)
                .fetch_one(pool)
                .await
                .expect("count");
        count
    };

    let (status, _, bytes) = send(
        &state,
        as_session(&session, "POST", "/v1/checkout/intents", Some(&intent())),
    )
    .await;
    let text = String::from_utf8_lossy(&bytes);
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text}");
    assert!(text.contains("not selling right now"), "{text}");
    assert_eq!(
        prepared().await,
        0,
        "no checkout exists for a paused listing"
    );
    // And with no checkout there is nothing for the hosted page to take over.
    let (status, _, _) = send(
        &state,
        as_session(
            &session,
            "POST",
            "/v1/checkout/sessions",
            Some(&json!({"checkout_id": "01NOSUCHCHECKOUT", "token": "none"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // The control: the owner accepts, routes a payee, the operator resumes — and the very same
    // request prepares a checkout.
    owner_accepts(&state, &fx, &workspace_id).await;
    owner_routes_a_payee(&state, &fx, &workspace_id).await;
    the_payee_can_receive(&state, &workspace_id).await;
    let mut options = fx.options(false);
    options.pause = Some(false);
    run::import(&state, &fx.parsed(), &options, &fx.pictures)
        .await
        .expect("a resume");
    let (status, _, bytes) = send(
        &state,
        as_session(&session, "POST", "/v1/checkout/intents", Some(&intent())),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    assert_eq!(prepared().await, 1);
}

// ── the provider's page (spec 046) ────────────────────────────────────────────

async fn provider(state: &AppState, handle: &str) -> (StatusCode, Value) {
    let (status, value, _) = get(state, &format!("/v1/providers/{handle}")).await;
    (status, value)
}

/// The import gives the workspace a public page: `GET /v1/providers/{handle}` names the provider
/// and lists its sellers as their own profiles state them, each seller's profile names the
/// provider back, and the page's handle is a root address a crawler is told about — held in the
/// sellers' handle space without being a seller.
#[tokio::test]
async fn the_import_gives_the_provider_a_page_that_lists_its_sellers() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = fixture();
    let report = fx.import(&state, false).await;
    assert_eq!(report.page, Step::Create, "{}", report.render());
    assert!(report.page_held.is_empty());
    let name = fx.roster["workspace"]["name"]
        .as_str()
        .expect("a name")
        .to_owned();

    let (status, page) = provider(&state, &fx.page).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["handle"], fx.page);
    assert_eq!(page["name"], name);
    assert_eq!(page["href"], format!("/@{}", fx.page));
    assert_eq!(page["counts"], json!({"human": 1, "agent": 1, "team": 1}));
    let sellers = page["sellers"].as_array().expect("sellers");
    let listed: Vec<&str> = sellers
        .iter()
        .map(|seller| seller["handle"].as_str().expect("a handle"))
        .collect();
    assert_eq!(
        listed,
        [fx.human.as_str(), fx.agent.as_str(), fx.team.as_str()]
    );
    let human = &sellers[0];
    assert_eq!(human["display_name"], "Mara L.");
    assert_eq!(human["tagline"], "Full Stack Engineer");
    assert_eq!(human["kind"], "human");
    assert_eq!(human["badges"], json!(["human"]));
    assert_eq!(human["href"], format!("/@{}", fx.human));
    assert!(
        human["avatar_url"]
            .as_str()
            .expect("a picture")
            .starts_with("/v1/avatars/")
    );
    assert_eq!(
        human["offer"],
        json!({
            "mode": "fixed_price", "list_price_minor": 4_900, "floor_minor": 4_900,
            // Listed with its price and not on sale: nobody has accepted the seller terms yet.
            "block_nanos": "3600000000000", "currency": "USD", "paused": true,
        })
    );
    assert!(
        sellers[2]["avatar_url"].is_null(),
        "a team with no picture has none here"
    );
    // Every key the page carries about a seller, so a private one cannot arrive unnoticed.
    let mut keys: Vec<&str> = human
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "avatar_url",
            "badges",
            "display_name",
            "handle",
            "href",
            "kind",
            "offer",
            "tagline"
        ]
    );
    let mut top: Vec<&str> = page
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    top.sort_unstable();
    assert_eq!(
        top,
        [
            "counts", "handle", "href", "name", "next", "per_kind", "sellers"
        ],
        "no workspace id, no owner"
    );
    assert_eq!(
        page["next"],
        json!({"human": null, "agent": null, "team": null}),
        "a provider that fits in one read has nothing to continue"
    );

    // Each seller's own profile names its provider, and a seller of no workspace names none.
    for handle in fx.handles() {
        assert_eq!(
            public(&state, &handle).await["provider"],
            json!({"handle": fx.page, "name": name, "href": format!("/@{}", fx.page)}),
            "{handle}"
        );
    }

    // The page's handle is held, is nobody's profile and sells nothing.
    let (_, held, _) = get(&state, &format!("/v1/handles/{}", fx.page)).await;
    assert_eq!(held["state"], "held");
    let (status, _, _) = get(&state, &format!("/v1/profiles/{}", fx.page)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = get(&state, &format!("/v1/sellers/{}/market", fx.page)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // A seller's handle is not a provider's page.
    assert_eq!(provider(&state, &fx.human).await.0, StatusCode::NOT_FOUND);
    assert_eq!(
        provider(&state, "Not-A-Handle").await.0,
        StatusCode::NOT_FOUND
    );

    // A crawler is told the page exists, beside the sellers' own.
    let after = fx.page.chars().take(fx.page.len() - 1).collect::<String>();
    let (status, listed, _) = get(
        &state,
        &format!("/v1/profiles/published?limit=5&after={after}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(listed["handles"][0], fx.page, "{listed}");

    // A second run changes nothing, the page included.
    let before = snapshot(&state, &fx).await;
    let again = fx.import(&state, false).await;
    assert_eq!(again.page, Step::Unchanged);
    assert_eq!(again.changes(), 0, "{}", again.render());
    assert_eq!(snapshot(&state, &fx).await, before);
}

/// A change of a seller's price is published a second time on the provider's topic, which is what the
/// provider's open page follows (FR-012). A seller with no published card is on no page, so its
/// change is on its own topic only: the other one would say whose it is.
#[tokio::test]
async fn a_listing_change_is_also_on_the_topic_of_the_page_that_lists_the_seller() {
    let Some(state) = app_state().await else {
        return;
    };
    let mut fx = fixture();
    fx.import(&state, false).await;
    let pool = state.pool.as_ref().expect("a pool");
    let on = async |topic: String| -> Vec<Value> {
        sqlx::query_scalar(
            "SELECT data FROM ever_now_outbox
              WHERE topic = $1 AND event_type = 'listing.updated' ORDER BY id",
        )
        .bind(topic)
        .fetch_all(pool)
        .await
        .expect("the events")
    };
    let page = format!("provider/{}", fx.page);
    let before = on(page.clone()).await.len();

    fx.roster["sellers"][1]["listing"]["hourly_rate_minor"] = json!(3_900);
    fx.import(&state, false).await;
    let followed = on(page.clone()).await;
    assert_eq!(followed.len(), before + 1, "{followed:?}");
    let own = on(format!("seller/{}", fx.agent)).await;
    assert_eq!(followed.last(), own.last(), "the same event, whole");
    assert_eq!(followed[before]["seller"], fx.agent);

    sqlx::query("DELETE FROM p_profiles.profile WHERE handle = $1")
        .bind(&fx.agent)
        .execute(pool)
        .await
        .expect("no card");
    let mut conn = pool.acquire().await.expect("a connection");
    let unlisted = ever_now_plugin_api::Effects::none().event(ever_now_core::PendingEvent::new(
        format!("seller/{}", fx.agent),
        "listing.updated",
        json!({ "seller": fx.agent }),
    ));
    let filled = ever_now_checkout::sale_facts::fill(&mut conn, unlisted)
        .await
        .expect("filled");
    assert_eq!(filled.len(), 1, "{filled:?}");
}

/// What the page leaves out and when it is not there at all: a seller its workspace deactivated is
/// not listed, a paused one is listed as paused, a suspended workspace has no page and its sellers
/// name no provider — and each is undone by undoing its cause.
#[tokio::test]
async fn a_page_lists_only_what_is_public_and_a_suspended_provider_has_none() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = fixture();
    let report = fx.import(&state, false).await;
    let workspace_id = report.workspace_id.clone().expect("a workspace");
    let pool = state.pool.as_ref().expect("a pool");
    let handles_of = |page: &Value| -> Vec<String> {
        page["sellers"]
            .as_array()
            .expect("sellers")
            .iter()
            .map(|seller| seller["handle"].as_str().expect("a handle").to_owned())
            .collect()
    };

    // Deactivated: off the page, and the count follows.
    sqlx::query("UPDATE account SET deactivated_at = now() WHERE handle = $1")
        .bind(&fx.agent)
        .execute(pool)
        .await
        .expect("deactivate");
    let (_, page) = provider(&state, &fx.page).await;
    assert_eq!(handles_of(&page), [fx.human.clone(), fx.team.clone()]);
    assert_eq!(page["counts"]["agent"], 0);
    sqlx::query("UPDATE account SET deactivated_at = NULL WHERE handle = $1")
        .bind(&fx.agent)
        .execute(pool)
        .await
        .expect("reactivate");
    assert_eq!(
        handles_of(&provider(&state, &fx.page).await.1).len(),
        3,
        "the control"
    );

    // Paused: still listed, and the page says so.
    let mut paused = fx.options(false);
    paused.pause = Some(true);
    run::import(&state, &fx.parsed(), &paused, &fx.pictures)
        .await
        .expect("a pausing run");
    let (_, page) = provider(&state, &fx.page).await;
    assert_eq!(handles_of(&page).len(), 3);
    assert!(
        page["sellers"]
            .as_array()
            .expect("sellers")
            .iter()
            .all(|seller| seller["offer"]["paused"] == true
                && seller["offer"]["list_price_minor"].is_i64()),
        "{page}"
    );

    // Suspended: no page, and no seller names it.
    let mut conn = pool.acquire().await.expect("a connection");
    ever_now_auth::workspace::set_suspended(
        &mut conn,
        &workspace_id,
        Some("a test"),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("suspend");
    assert_eq!(provider(&state, &fx.page).await.0, StatusCode::NOT_FOUND);
    assert!(public(&state, &fx.human).await["provider"].is_null());
    ever_now_auth::workspace::set_suspended(
        &mut conn,
        &workspace_id,
        None,
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("lift");
    assert_eq!(
        provider(&state, &fx.page).await.0,
        StatusCode::OK,
        "the control"
    );
}

/// A screen that passes handles and holds every display name.
#[derive(Debug)]
struct HoldNames;
#[async_trait::async_trait]
impl ever_now_moderation_api::ModerationScreen for HoldNames {
    async fn screen(&self, request: &ever_now_moderation_api::ScreenRequest) -> Verdict {
        if request.surface == ever_now_moderation_api::Surface::ProfileDisplayName {
            Verdict::Unsure {
                categories: Vec::new(),
            }
        } else {
            Verdict::Pass
        }
    }
}

/// The page's name is screened like a display name. Held, the handle is claimed and there is no
/// page; the approval's own write publishes it — to the workspace, never as a card at a handle
/// that is not a seller.
#[tokio::test]
async fn a_held_page_name_is_no_page_until_it_is_approved() {
    let Some(state) = app_state().await else {
        return;
    };
    let holding = state
        .clone()
        .with_screen(Some(Arc::new(HoldNames)), Some("test-policy".to_owned()));
    let fx = fixture();
    let report = fx.import(&holding, false).await;
    assert_eq!(report.page, Step::Create);
    assert_eq!(report.page_held.len(), 1, "{}", report.render());
    assert!(report.render().contains("not public yet"));
    assert_eq!(provider(&state, &fx.page).await.0, StatusCode::NOT_FOUND);
    assert!(public(&state, &fx.human).await["provider"].is_null());
    let (_, held, _) = get(&state, &format!("/v1/handles/{}", fx.page)).await;
    assert_eq!(
        held["state"], "held",
        "the handle is the workspace's all the same"
    );

    // What a staff approval of that review does, through the function the approval calls.
    let name = fx.roster["workspace"]["name"]
        .as_str()
        .expect("a name")
        .to_owned();
    let pool = state.pool.as_ref().expect("a pool");
    let mut conn = pool.acquire().await.expect("a connection");
    ever_now_auth::workspace::publish_page_name(&mut conn, &fx.page, &name)
        .await
        .expect("the approval's write");
    let (status, page) = provider(&state, &fx.page).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["name"], name);
    let cards: i64 =
        sqlx::query_scalar("SELECT count(*)::BIGINT FROM p_profiles.profile WHERE handle = $1")
            .bind(&fx.page)
            .fetch_one(pool)
            .await
            .expect("count");
    assert_eq!(cards, 0, "the page's handle never becomes a seller's card");
    // And the import, run again with a screen that passes, finds nothing left to do for the page.
    let settled = fx.import(&state, false).await;
    assert_eq!(settled.page, Step::Unchanged, "{}", settled.render());
}

/// A page handle somebody else holds skips the page and nothing else; and a workspace's page
/// handle is set once.
#[tokio::test]
async fn a_page_handle_held_elsewhere_skips_the_page_only() {
    let Some(state) = app_state().await else {
        return;
    };
    let mut fx = fixture();
    let pool = state.pool.as_ref().expect("a pool");
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    let (stranger, _) = ever_now_auth::find_or_create_account(
        &mut tx,
        &format!("{}@example.test", unique("stranger")),
    )
    .await
    .expect("a stranger");
    ever_now_auth::claim_handle(&mut tx, &stranger.id, &fx.page)
        .await
        .expect("the stranger's handle");
    tx.commit().await.expect("commit");

    let report = fx.import(&state, false).await;
    assert!(
        matches!(&report.page, Step::Skipped(why) if why.contains("outside this workspace")),
        "{}",
        report.render()
    );
    assert_eq!(report.problems(), 1);
    assert_eq!(
        step(&report, &fx.human).account,
        Step::Create,
        "the sellers are listed"
    );
    assert_eq!(provider(&state, &fx.page).await.0, StatusCode::NOT_FOUND);

    // A free handle is then claimed — and a third one is refused: the page's handle is set once.
    let first = format!("{}a", fx.page);
    fx.roster["workspace"]["handle"] = json!(first);
    assert_eq!(fx.import(&state, false).await.page, Step::Create);
    assert_eq!(provider(&state, &first).await.0, StatusCode::OK);
    fx.roster["workspace"]["handle"] = json!(format!("{}b", fx.page));
    let moved = fx.import(&state, false).await;
    assert!(
        matches!(&moved.page, Step::Skipped(why) if why.contains("set once")),
        "{}",
        moved.render()
    );
    assert_eq!(
        provider(&state, &first).await.0,
        StatusCode::OK,
        "the page stays where it is"
    );
}

/// A roster that breaks a rule is refused whole, with every problem named, before the database is
/// asked for anything.
#[tokio::test]
async fn a_roster_that_breaks_a_rule_is_refused_whole() {
    let Some(state) = app_state().await else {
        return;
    };
    let mut fx = fixture();
    fx.roster["sellers"][0]["handle"] = json!("admin");
    fx.roster["sellers"][1]["listing"]["hourly_rate_minor"] = json!(100);
    // A reference filed under a name that is not a seller of this roster would never be read.
    fx.roster["ops"] = json!({
        "instance_url": "https://ops-app.ever.co",
        "provider_ref": "prov-1",
        "refs": {"quill-vosari": "agent-77"},
    });
    let refused = run::import(&state, &fx.parsed(), &fx.options(false), &fx.pictures)
        .await
        .expect_err("a roster that breaks three rules");
    assert!(refused.contains("3 rule(s)"), "{refused}");
    assert!(
        refused.contains("ops.refs names `quill-vosari`"),
        "{refused}"
    );
    assert!(refused.contains("admin:"), "{refused}");
    assert!(refused.contains("minimum sale"), "{refused}");
    let owner: i64 = sqlx::query_scalar("SELECT count(*)::BIGINT FROM account WHERE email = $1")
        .bind(&fx.owner_email)
        .fetch_one(state.pool.as_ref().expect("a pool"))
        .await
        .expect("count");
    assert_eq!(owner, 0, "nothing was written, the owner included");
}

/// A seller nobody lists has `provider: null` — the key present, the value absent — and two
/// providers side by side each list their own sellers and nobody else's.
#[tokio::test]
async fn a_personal_seller_has_no_provider_and_two_providers_list_only_their_own() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool");

    // Two providers, and a person who sells for themselves: an account with a handle and a card,
    // in no workspace.
    let one = fixture();
    let two = fixture();
    let email = format!("{}@example.test", unique("solo"));
    let solo = format!("so-{}", one.human.trim_start_matches("hu-"));
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    let (account, _) = ever_now_auth::find_or_create_account(&mut tx, &email)
        .await
        .expect("an account");
    ever_now_auth::claim_handle(&mut tx, &account.id, &solo)
        .await
        .expect("their handle");
    tx.commit().await.expect("commit");
    drop(conn);
    let session = session_of(&state, &email).await;
    let (status, _, bytes) = send(
        &state,
        as_session(
            &session,
            "PUT",
            "/v1/my/profile",
            Some(&json!({"kind": "human", "display_name": "Solo Seller"})),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let card = public(&state, &solo).await;
    assert!(
        card.as_object().expect("a card").contains_key("provider"),
        "the key is always there: {card}"
    );
    assert!(card["provider"].is_null(), "{card}");

    // The two providers, imported side by side.
    one.import(&state, false).await;
    two.import(&state, false).await;
    let listed = |page: &Value| -> Vec<String> {
        let mut handles: Vec<String> = page["sellers"]
            .as_array()
            .expect("sellers")
            .iter()
            .map(|seller| seller["handle"].as_str().expect("a handle").to_owned())
            .collect();
        handles.sort();
        handles
    };
    let sorted = |mut handles: Vec<String>| {
        handles.sort();
        handles
    };
    let (status, first) = provider(&state, &one.page).await;
    assert_eq!(status, StatusCode::OK);
    let (status, second) = provider(&state, &two.page).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed(&first), sorted(one.handles()));
    assert_eq!(listed(&second), sorted(two.handles()));
    assert_ne!(first["name"], second["name"]);
    // Each seller names its own provider, and the control above names none.
    assert_eq!(
        public(&state, &one.agent).await["provider"]["handle"],
        one.page
    );
    assert_eq!(
        public(&state, &two.agent).await["provider"]["handle"],
        two.page
    );
}

/// What staff suspend comes off the page: a suspended SELLER is not listed, and a suspended PAGE
/// ACCOUNT takes the whole page down with it — the page itself, the "Listed by" line on every
/// seller, and the page's entry in the sitemap — until the suspension is lifted.
#[tokio::test]
async fn a_suspended_seller_is_not_listed_and_a_suspended_page_account_has_no_page() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool");
    let fx = fixture();
    fx.import(&state, false).await;
    let suspend = |handle: String, on: bool| async move {
        sqlx::query(if on {
            "UPDATE account SET suspended_at = now() WHERE handle = $1"
        } else {
            "UPDATE account SET suspended_at = NULL WHERE handle = $1"
        })
        .bind(handle)
        .execute(pool)
        .await
        .expect("the suspension");
    };
    // The sitemap's read, asked from just before the page's handle: it is the next one, or absent.
    let before: String = fx.page.chars().take(fx.page.len() - 1).collect();
    let in_sitemap = || async {
        let (status, value, _) = get(
            &state,
            &format!("/v1/profiles/published?limit=5&after={before}"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{value}");
        value["handles"][0] == fx.page
    };

    // A seller staff suspended.
    suspend(fx.agent.clone(), true).await;
    let (status, page) = provider(&state, &fx.page).await;
    assert_eq!(status, StatusCode::OK);
    let handles: Vec<&str> = page["sellers"]
        .as_array()
        .expect("sellers")
        .iter()
        .filter_map(|seller| seller["handle"].as_str())
        .collect();
    assert!(!handles.contains(&fx.agent.as_str()), "{handles:?}");
    assert_eq!(handles.len(), 2, "the control: its neighbours are listed");
    assert_eq!(page["counts"]["agent"], 0);
    suspend(fx.agent.clone(), false).await;
    assert_eq!(provider(&state, &fx.page).await.1["counts"]["agent"], 1);

    // The page's own account.
    assert!(
        in_sitemap().await,
        "the control: the page is in the sitemap"
    );
    suspend(fx.page.clone(), true).await;
    assert_eq!(provider(&state, &fx.page).await.0, StatusCode::NOT_FOUND);
    assert!(
        public(&state, &fx.human).await["provider"].is_null(),
        "no seller names a page that is down"
    );
    assert!(!in_sitemap().await, "and no crawler is told about it");
    suspend(fx.page.clone(), false).await;
    assert_eq!(provider(&state, &fx.page).await.0, StatusCode::OK);
    assert_eq!(
        public(&state, &fx.human).await["provider"]["handle"],
        fx.page
    );
    assert!(in_sitemap().await);
}

/// A seller taken off the market takes their picture with them: the address stops answering. What a
/// browser or a CDN already holds is not this route's to take back. The control is the neighbour, and the same address once the seller is back.
#[tokio::test]
async fn a_deactivated_seller_has_no_picture() {
    use ever_now_api::deactivate_seller::deactivate_seller;

    let Some(state) = app_state().await else {
        return;
    };
    let fx = fixture();
    fx.import(&state, false).await;
    let picture = async |handle: &str| {
        let (status, _, _) = get(&state, &format!("/v1/avatars/{handle}")).await;
        status
    };
    assert_eq!(picture(&fx.human).await, StatusCode::OK);

    deactivate_seller(&state, &fx.human, true, "left the team", None, true)
        .await
        .expect("off the market");
    assert_eq!(picture(&fx.human).await, StatusCode::NOT_FOUND);
    assert_eq!(picture(&fx.agent).await, StatusCode::OK);

    deactivate_seller(&state, &fx.human, false, "back on the team", None, true)
        .await
        .expect("back");
    assert_eq!(picture(&fx.human).await, StatusCode::OK);
}

/// The page's handle is held in the sellers' handle space and is not a seller: it has no profile,
/// no market and nothing to buy, a search does not find it as one, and a roster cannot make it
/// one.
#[tokio::test]
async fn the_page_handle_cannot_be_reached_as_a_seller() {
    let Some(state) = app_state().await else {
        return;
    };
    let fx = fixture();
    fx.import(&state, false).await;
    assert_eq!(provider(&state, &fx.page).await.0, StatusCode::OK);

    for path in [
        format!("/v1/profiles/{}", fx.page),
        format!("/v1/sellers/{}/market", fx.page),
        format!("/v1/avatars/{}", fx.page),
    ] {
        let (status, _, _) = get(&state, &path).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
    let (bought, refusal) = try_to_buy(&state, &fx.page).await;
    assert_eq!(
        bought,
        StatusCode::NOT_FOUND,
        "nothing is bought from a page: {refusal}"
    );
    assert!(refusal.contains("lists no time"), "{refusal}");
    let (status, found, _) = get(&state, &format!("/v1/search?q={}", fx.page)).await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(
        found["sellers"],
        json!([]),
        "a search finds sellers, and the page is not one: {found}"
    );
    // The control: the same search finds a seller the page lists.
    let (_, found, _) = get(&state, &format!("/v1/search?q={}", fx.human)).await;
    assert_eq!(found["sellers"][0]["handle"], fx.human, "{found}");
    // The handle state says somebody holds it, which is all a stranger is told.
    let (_, held, _) = get(&state, &format!("/v1/handles/{}", fx.page)).await;
    assert_eq!(held["state"], "held");

    // A roster that names the page's handle as a seller is skipped for that row: the name is the
    // workspace's own, and it stays a page.
    let mut again = Fixture {
        roster: fx.roster.clone(),
        human: fx.human.clone(),
        agent: fx.agent.clone(),
        team: fx.team.clone(),
        owner_email: fx.owner_email.clone(),
        page: fx.page.clone(),
        pictures: Pictures::default(),
    };
    again.pictures.set(&avatar(&fx.human), PNG);
    again.pictures.set(&avatar(&fx.agent), PNG);
    let mut extra = fx.roster["sellers"][1].clone();
    extra["handle"] = json!(fx.page);
    extra
        .as_object_mut()
        .expect("a seller")
        .remove("avatar_url");
    again.roster["sellers"]
        .as_array_mut()
        .expect("sellers")
        .push(extra);
    again.roster["workspace"]
        .as_object_mut()
        .expect("workspace")
        .remove("handle");
    let report = again.import(&state, false).await;
    let row = step(&report, &fx.page);
    assert!(
        matches!(&row.account, Step::Skipped(why) if why.contains("a page is not a seller")),
        "{row:?}"
    );
    let (status, _, _) = get(&state, &format!("/v1/profiles/{}", fx.page)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "still not a seller");
    assert_eq!(provider(&state, &fx.page).await.0, StatusCode::OK);
}

/// A provider with more sellers of a kind than one read returns: the page is bounded, says how
/// many there are in all, and hands the cursor for the rest — and reading it costs the same four
/// queries whether it lists three sellers or three hundred.
#[tokio::test]
async fn a_large_provider_is_read_in_bounded_pages() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool");
    let fx = fixture();
    let report = fx.import(&state, false).await;
    let workspace_id = report.workspace_id.clone().expect("a workspace");
    let per_kind = usize::try_from(ever_now_auth::workspace::PAGE_SELLERS_PER_KIND).unwrap();
    // 205 more agents, each with a card, written the fast way: this test is about reading a large
    // provider, not about creating one.
    let extra = per_kind + 5;
    let tag: String = fx.agent.trim_start_matches("ag-").to_owned();
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    for (label, sql) in [
        (
            "accounts",
            "INSERT INTO account (id, email, handle, workspace_id, created_at)
             SELECT 'bulk-' || $2 || '-' || lpad(n::TEXT, 4, '0'), NULL,
                    'bk-' || $2 || '-' || lpad(n::TEXT, 4, '0'), $1,
                    now() + (n || ' milliseconds')::INTERVAL
               FROM generate_series(1, $3::INT) n",
        ),
        (
            "requests",
            "INSERT INTO workspace_account_request (workspace_id, handle, idempotency_key, account_id, kind)
             SELECT $1, 'bk-' || $2 || '-' || lpad(n::TEXT, 4, '0'),
                    'bulk:' || $2 || ':' || n, 'bulk-' || $2 || '-' || lpad(n::TEXT, 4, '0'), 'agent'
               FROM generate_series(1, $3::INT) n",
        ),
        (
            "cards",
            "INSERT INTO p_profiles.profile (handle, kind, display_name)
             SELECT 'bk-' || $2 || '-' || lpad(n::TEXT, 4, '0'), 'agent', 'Bulk Agent ' || n
               FROM generate_series(1, $3::INT) n",
        ),
    ] {
        sqlx::query(sql)
            .bind(&workspace_id)
            .bind(&tag)
            .bind(i32::try_from(extra).unwrap())
            .execute(&mut *tx)
            .await
            .unwrap_or_else(|error| panic!("{label}: {error}"));
    }
    tx.commit().await.expect("commit");
    drop(conn);
    let total = i64::try_from(extra + 1).unwrap();

    let (status, page) = provider(&state, &fx.page).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["per_kind"], json!(per_kind));
    assert_eq!(
        page["counts"]["agent"],
        json!(total),
        "the count is the provider's"
    );
    assert_eq!(page["counts"]["human"], 1);
    let of_kind = |page: &Value, kind: &str| -> Vec<String> {
        page["sellers"]
            .as_array()
            .expect("sellers")
            .iter()
            .filter(|seller| seller["kind"] == kind)
            .map(|seller| seller["handle"].as_str().expect("a handle").to_owned())
            .collect()
    };
    let first = of_kind(&page, "agent");
    assert_eq!(first.len(), per_kind, "one read is bounded");
    assert_eq!(first[0], fx.agent, "in the order the provider created them");
    assert_eq!(
        of_kind(&page, "human").len(),
        1,
        "the other kinds are whole"
    );
    let cursor = page["next"]["agent"].as_str().expect("a cursor").to_owned();
    assert_eq!(&cursor, first.last().expect("a last seller"));
    assert!(page["next"]["human"].is_null() && page["next"]["team"].is_null());

    // The rest, by the cursor: the six that did not fit, and then no more.
    let (status, rest, _) = get(
        &state,
        &format!("/v1/providers/{}?kind=agent&after={cursor}", fx.page),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{rest}");
    let second = of_kind(&rest, "agent");
    assert_eq!(second.len(), 6);
    assert!(rest["next"]["agent"].is_null(), "{rest}");
    assert_eq!(
        rest["sellers"].as_array().map(Vec::len),
        Some(6),
        "that kind only"
    );
    assert!(
        first.iter().all(|handle| !second.contains(handle)),
        "no seller is read twice"
    );
    assert_eq!(rest["counts"]["agent"], json!(total));
    assert!(
        rest["counts"]["human"].is_null() && rest["counts"]["team"].is_null(),
        "a read of one kind does not count the others: {}",
        rest["counts"]
    );
    // A cursor that is nobody's starts that kind over; it is never an error or an empty page.
    let (status, over, _) = get(
        &state,
        &format!("/v1/providers/{}?kind=agent&after=no-such-seller", fx.page),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(of_kind(&over, "agent"), first);

    // A kind that is not one is refused, and the read is the profile route's kind of read: it
    // answers a conditional request with 304.
    let (status, _, _) = get(&state, &format!("/v1/providers/{}?kind=robot", fx.page)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let response = router(state.clone())
        .oneshot(
            Request::builder()
                .uri(format!("/v1/providers/{}", fx.page))
                .body(Body::empty())
                .expect("a request"),
        )
        .await
        .expect("the router answers");
    let etag = response
        .headers()
        .get("etag")
        .expect("an ETag, as on a profile")
        .clone();
    let again = router(state.clone())
        .oneshot(
            Request::builder()
                .uri(format!("/v1/providers/{}", fx.page))
                .header("if-none-match", etag)
                .body(Body::empty())
                .expect("a request"),
        )
        .await
        .expect("the router answers");
    assert_eq!(again.status(), StatusCode::NOT_MODIFIED);
}
