// SPDX-License-Identifier: Apache-2.0
//! `ever_now_api::rename_seller` against real Postgres, on sellers the roster import listed (the
//! way the sellers it exists for were listed).
//!
//! Every refusal has its control in the same file: the rename that goes through is the proof that
//! a refused one was refused for its reason and not because nothing could be renamed.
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
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use async_trait::async_trait;
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use ever_now_api::rename_seller::{NewName, Outcome, StaffApproval, rename_seller};
use ever_now_api::roster::run::{self, ImageSource, Options, Step};
use ever_now_api::roster::{DEFAULT_AVATAR_HOSTS, Roster};
use ever_now_api::{AppState, plugins, router};
use ever_now_db::{PgPool, apply as apply_migrations, connect};
use ever_now_moderation_api::fake::FixedScreen;
use ever_now_moderation_api::{FailureClass, ModerationScreen, ScreenRequest, Verdict};
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use tower::ServiceExt as _;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — a rename that \
             moves a seller's rows must not be skipped silently"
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

/// A name nothing else holds, in letters only after the label so no two fold to one skeleton.
fn unique(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() % 1_000_000_000)
        .unwrap_or_default();
    let tail: String = format!("{nanos}x{}", NEXT.fetch_add(1, Ordering::Relaxed))
        .chars()
        .map(|c| match c {
            '0'..='9' => char::from(b'a' + (c as u8 - b'0')),
            other => other,
        })
        .collect();
    format!("{label}{tail}")
}

async fn app_state() -> Option<AppState> {
    let root = std::env::temp_dir().join(unique("ever-now-rename-fs-"));
    let store = ever_now_plugin_storage_fs::FsStore::new(&root).expect("a filesystem store");
    let rail = Arc::new(ever_now_plugin_payments_fake::FakeRail::new());
    let mut state = AppState::new(Hub::new())
        .with_pool(pool().await?)
        .with_storage(Arc::new(store))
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

/// The same state, judged by a screen that holds every line.
fn holding(state: &AppState) -> AppState {
    state.clone().with_screen(
        Some(Arc::new(FixedScreen::new(Verdict::Fail {
            categories: Vec::new(),
        }))),
        Some("test-policy".to_owned()),
    )
}

/// The same state, with a screen that cannot answer: the model gateway refuses every call, as it
/// does when its billing stops (a 4xx).
fn screen_down(state: &AppState) -> AppState {
    screen_down_with(state, FailureClass::Http4xx)
}

/// The same state, with a screen that cannot answer, for `class`.
fn screen_down_with(state: &AppState, class: FailureClass) -> AppState {
    state.clone().with_screen(
        Some(Arc::new(FixedScreen::new(Verdict::Unavailable { class }))),
        Some("test-policy".to_owned()),
    )
}

/// A screen that answers `answer`, and on its first call writes a ledger account for `seller` from
/// another connection: money that lands while a run is between its two reads of the seller's
/// history.
#[derive(Debug)]
struct MoneyLandsMeanwhile {
    pool: PgPool,
    seller: String,
    answer: Verdict,
    landed: AtomicBool,
}

#[async_trait]
impl ModerationScreen for MoneyLandsMeanwhile {
    async fn screen(&self, _request: &ScreenRequest) -> Verdict {
        if !self.landed.swap(true, Ordering::SeqCst) {
            sqlx::query(
                "INSERT INTO ledger_account (key, kind, currency)
                 VALUES ('seller:' || $1, 'liability', 'USD')",
            )
            .bind(&self.seller)
            .execute(&self.pool)
            .await
            .expect("the ledger account lands, committed, outside the run");
        }
        self.answer.clone()
    }
}

/// The run was refused, and the sentence says why.
fn refused(result: Result<Outcome, String>, says: &str) {
    match result {
        Err(why) => assert!(why.contains(says), "expected `{says}` in: {why}"),
        Ok(outcome) => panic!("expected a refusal naming `{says}`, got {outcome:?}"),
    }
}

/// The states of every handle review of `name`, oldest first.
async fn review_states(pool: &PgPool, name: &str) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT state FROM p_moderation.submission
          WHERE surface = 'handle' AND subject_id = $1 ORDER BY created_at, id",
    )
    .bind(name)
    .fetch_all(pool)
    .await
    .expect("reviews")
}

/// The failure class each handle review of `name` was filed with, oldest first.
async fn filed_classes(pool: &PgPool, name: &str) -> Vec<Option<String>> {
    sqlx::query_scalar(
        "SELECT c.failure_class FROM p_moderation.screen c
           JOIN p_moderation.submission s ON s.id = c.submission_id
          WHERE s.surface = 'handle' AND s.subject_id = $1 ORDER BY s.created_at, s.id",
    )
    .bind(name)
    .fetch_all(pool)
    .await
    .expect("screens")
}

/// How many staff approvals of the handle review of `name` this command wrote to the workspace's
/// audit log. A count, so a second row is seen.
async fn approvals(pool: &PgPool, workspace: &str, name: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*)::BIGINT FROM workspace_audit
          WHERE workspace_id = $1 AND action = 'moderation.approve'
            AND actor_kind = 'staff' AND actor_id = 'cli:rename-seller'
            AND detail->>'subject_id' = $2",
    )
    .bind(workspace)
    .bind(name)
    .fetch_one(pool)
    .await
    .expect("approvals")
}

/// Who decided each handle review of `name` (`None` while it waits), oldest first.
async fn deciders(pool: &PgPool, name: &str) -> Vec<Option<String>> {
    sqlx::query_scalar(
        "SELECT r.decided_by FROM p_moderation.review r
           JOIN p_moderation.submission s ON s.id = r.submission_id
          WHERE s.surface = 'handle' AND s.subject_id = $1 ORDER BY s.created_at, s.id",
    )
    .bind(name)
    .fetch_all(pool)
    .await
    .expect("reviews")
}

/// A person rejects the waiting handle review of `name` in the console.
async fn reject(pool: &PgPool, name: &str) {
    let id: String = sqlx::query_scalar(
        "SELECT id FROM p_moderation.submission
          WHERE surface = 'handle' AND subject_id = $1 AND state = 'held'",
    )
    .bind(name)
    .fetch_one(pool)
    .await
    .expect("the waiting review");
    let mut conn = pool.acquire().await.expect("a connection");
    ever_now_plugin_moderation_ai::store::settle(
        &mut conn,
        &id,
        false,
        "test-staff",
        Some("not this name"),
        time::OffsetDateTime::now_utc(),
    )
    .await
    .expect("a rejection");
}

/// A held item of any surface, filed under `subject` and owned by `owner`.
async fn held_item(pool: &PgPool, surface: &str, subject: &str, owner: Option<&str>) {
    sqlx::query(
        "INSERT INTO p_moderation.submission
             (id, surface, subject_kind, subject_id, content, digest, state, subject_owner)
         VALUES ($1, $2, $2, $3, 'x', 'd', 'held', $4)",
    )
    .bind(unique("sub"))
    .bind(surface)
    .bind(subject)
    .bind(owner)
    .execute(pool)
    .await
    .expect("a held item");
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x00\x01";

/// Every picture the roster names is the same small PNG.
struct OnePicture;

impl ImageSource for OnePicture {
    fn fetch<'a>(
        &'a self,
        _url: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, String>> + Send + 'a>> {
        Box::pin(async { Ok(PNG.to_vec()) })
    }

    fn same_picture(&self, _stored: &[u8], _fetched: &[u8]) -> bool {
        false
    }
}

/// A person and a team they lead, listed by the roster import, and how to list them again.
struct Listed {
    tag: String,
    human: String,
    team: String,
    page: String,
    owner_email: String,
}

impl Listed {
    /// The roster, with the person under `human`.
    fn roster(&self, human: &str) -> Roster {
        let Self {
            tag, team, page, ..
        } = self;
        let listing = |minor: i64| json!({"currency": "USD", "hourly_rate_minor": minor, "block_hours": [10, 20, 40]});
        let roster = json!({
            "version": 1,
            "roster": format!("test-{tag}"),
            "workspace": {"name": format!("Rename {tag}"), "handle": page},
            "sellers": [
                {
                    "handle": human, "kind": "human", "display_name": "Mara L.",
                    "tagline": "Full Stack Engineer",
                    "bio": "Lead full-stack engineer.",
                    "skills": ["JavaScript"],
                    "links": [{"kind": "website", "url": "https://ever.tech/humans/mara"}],
                    "listing": listing(4_900),
                    "avatar_url": "https://ever.tech/assets/mara.png",
                },
                {
                    "handle": team, "kind": "team", "display_name": "Rocket Desk",
                    "tagline": "From idea to a first version",
                    "bio": "Mara L. leads it.",
                    "skills": ["React"],
                    "members": [
                        {"handle": human, "display_name": "Mara L.", "kind": "human", "role": "lead", "is_lead": true},
                    ],
                    "links": [{"kind": "website", "url": format!("https://ever.tech/teams/{team}")}],
                    "listing": {"currency": "USD", "hourly_rate_minor": 6_900, "block_hours": [10, 20, 40], "billing_mode": "team_rate"},
                },
            ],
        });
        Roster::parse(&roster.to_string()).expect("the roster parses")
    }

    async fn import(&self, state: &AppState, human: &str, owner_email: &str) -> run::Report {
        let options = Options {
            owner_email: owner_email.to_owned(),
            dry_run: false,
            avatar_hosts: DEFAULT_AVATAR_HOSTS
                .iter()
                .map(|host| (*host).to_owned())
                .collect(),
            digest: "test-digest".to_owned(),
            pause: None,
            staff_approve: None,
        };
        run::import(state, &self.roster(human), &options, &OnePicture)
            .await
            .expect("the import runs")
    }
}

async fn listed(state: &AppState) -> Listed {
    let tag = unique("r");
    let fx = Listed {
        human: format!("hu-{tag}"),
        team: format!("te-{tag}"),
        page: format!("pg-{tag}"),
        owner_email: format!("{}@example.test", unique("owner")),
        tag,
    };
    let report = fx.import(state, &fx.human, &fx.owner_email).await;
    assert_eq!(report.problems(), 0, "{}", report.render());
    fx
}

fn step<'a>(report: &'a run::Report, handle: &str) -> &'a run::SellerReport {
    report
        .sellers
        .iter()
        .find(|seller| seller.handle == handle)
        .unwrap_or_else(|| panic!("no report for {handle}"))
}

async fn get(state: &AppState, path: &str) -> (StatusCode, Value, Vec<u8>) {
    let response = router(state.clone())
        .oneshot(
            Request::builder()
                .uri(path)
                .body(Body::empty())
                .expect("a request"),
        )
        .await
        .expect("the router cannot fail");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("a body")
        .to_vec();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        bytes,
    )
}

async fn holder(pool: &PgPool, handle: &str) -> Option<String> {
    sqlx::query_scalar("SELECT id FROM account WHERE handle = $1")
        .bind(handle)
        .fetch_optional(pool)
        .await
        .expect("an account read")
}

async fn workspace_of(pool: &PgPool, account: &str) -> String {
    sqlx::query_scalar("SELECT workspace_id FROM account WHERE id = $1")
        .bind(account)
        .fetch_one(pool)
        .await
        .expect("the seller's workspace")
}

/// A Gauzy feed for the workspace.
async fn gauzy_connection(pool: &PgPool, workspace: &str) -> String {
    let connection = unique("gz");
    sqlx::query(
        "INSERT INTO p_gauzy.connection
             (id, workspace_id, api_url, tenant_id, organization_id, credential_ciphertext,
              credential_nonce, credential_key_id, created_by)
         VALUES ($1, $2, 'http://127.0.0.1:9', 't', 'o', decode('00', 'hex'), decode('00', 'hex'),
                 'k', 'test')",
    )
    .bind(&connection)
    .bind(workspace)
    .execute(pool)
    .await
    .expect("a Gauzy connection");
    connection
}

/// A Gauzy feed for the workspace, mapping `handle` as an account, as a member, and (the control)
/// as an instance ref, which is not a handle and must not move.
async fn gauzy_maps(pool: &PgPool, workspace: &str, handle: &str) -> String {
    let connection = gauzy_connection(pool, workspace).await;
    for kind in ["account", "member", "instance"] {
        sqlx::query(
            "INSERT INTO p_gauzy.employee_map (connection_id, worker_kind, worker_ref, employee_id)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(&connection)
        .bind(kind)
        .bind(handle)
        .bind(format!("emp-{kind}"))
        .execute(pool)
        .await
        .expect("a mapping");
    }
    connection
}

/// Two applications for a trial with `handle`: one from before it had a workspace, one under it.
async fn trial_applications(pool: &PgPool, workspace: &str, handle: &str) {
    for owner in [None, Some(workspace)] {
        sqlx::query(
            "INSERT INTO p_trials.application
                 (id, seller_handle, workspace_id, provider_key, buyer_account, work_email,
                  company_key, free_mail, what_they_want_to_do, hours, decide_by)
             VALUES ($1, $2, $3, COALESCE($3, $2), $1, 'ana@acme.example', 'acme.example', false,
                     'Port our worker.', 4, now() + interval '3 days')",
        )
        .bind(unique("trial"))
        .bind(handle)
        .bind(owner)
        .execute(pool)
        .await
        .expect("an application");
    }
}

/// A record on `feed` of another seller's time, naming `worker` as its worker of `kind`
/// (`account`, `member` or `instance`).
async fn gauzy_record(pool: &PgPool, feed: &str, kind: &str, worker: &str) {
    sqlx::query(
        "INSERT INTO p_gauzy.record
             (record_key, connection_id, source, seller_handle, slot_id, billing_day, billing_tz,
              worker_kind, worker_ref, minutes, version, reason)
         VALUES ($1, $2, 'ever_now_usage', $3, 'slot', current_date, 'UTC', $4, $5, 60, 1,
                 'test')",
    )
    .bind(unique("rec"))
    .bind(feed)
    .bind(unique("other-"))
    .bind(kind)
    .bind(worker)
    .execute(pool)
    .await
    .expect("an unsent Gauzy record");
}

async fn mapped_kinds(pool: &PgPool, connection: &str, handle: &str) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT worker_kind FROM p_gauzy.employee_map
          WHERE connection_id = $1 AND worker_ref = $2 ORDER BY worker_kind",
    )
    .bind(connection)
    .bind(handle)
    .fetch_all(pool)
    .await
    .expect("mappings")
}

/// The whole rename: a dry run writes nothing, the run moves the card, picture, listing, team
/// membership and Gauzy mappings under the new name, the old name is gone on every read, the
/// workspace's audit log has the row, and a second run writes nothing.
#[tokio::test]
async fn a_listed_seller_is_renamed_and_the_old_name_retired() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.clone().expect("a pool");
    let fx = listed(&state).await;
    let to = unique("nu-");
    let account = holder(&pool, &fx.human)
        .await
        .expect("the import created the seller");
    let workspace = workspace_of(&pool, &account).await;
    let feed = gauzy_maps(&pool, &workspace, &fx.human).await;
    trial_applications(&pool, &workspace, &fx.human).await;

    let dry = rename_seller(
        &state,
        &fx.human,
        &to,
        "test rename",
        Some("test operator"),
        None,
        false,
    )
    .await
    .expect("a dry run of a free name");
    let Outcome::Renamed { moved, applied, .. } = &dry else {
        panic!("a dry run of a rename not yet made: {dry:?}");
    };
    assert!(!applied);
    for kind in [
        ("card", 1),
        ("listing", 1),
        ("team memberships", 1),
        ("Gauzy worker mappings", 2),
        ("workspace record", 1),
        ("trial applications", 2),
        ("trial applications (one per company)", 1),
    ] {
        assert!(moved.contains(&kind), "{kind:?} in {moved:?}");
    }
    assert!(
        dry.render(&fx.human, &to)
            .contains("dry run: nothing written")
    );
    assert_eq!(
        holder(&pool, &fx.human).await.as_deref(),
        Some(account.as_str())
    );
    assert_eq!(holder(&pool, &to).await, None, "a dry run writes nothing");
    assert_eq!(
        mapped_kinds(&pool, &feed, &fx.human).await,
        ["account", "instance", "member"],
        "a dry run moves no mapping"
    );

    let done = rename_seller(
        &state,
        &fx.human,
        &to,
        "test rename",
        Some("test operator"),
        None,
        true,
    )
    .await
    .expect("the rename");
    let Outcome::Renamed {
        moved: moved_now,
        applied: true,
        ..
    } = &done
    else {
        panic!("the rename was made: {done:?}");
    };
    assert_eq!(moved_now, moved, "the dry run's counts are the run's");
    assert_eq!(
        holder(&pool, &to).await.as_deref(),
        Some(account.as_str()),
        "the same account"
    );
    assert_eq!(holder(&pool, &fx.human).await, None);

    // The seller still finds who applied for a trial, and a company's one trial still counts.
    let applications: Vec<(String, String)> = sqlx::query_as(
        "SELECT seller_handle, provider_key FROM p_trials.application
          WHERE seller_handle IN ($1, $2) ORDER BY workspace_id NULLS FIRST",
    )
    .bind(&fx.human)
    .bind(&to)
    .fetch_all(&pool)
    .await
    .expect("the applications");
    assert_eq!(
        applications,
        [(to.clone(), to.clone()), (to.clone(), workspace.clone())]
    );

    // The Gauzy feed finds the seller under the new name; the instance ref is not a handle.
    assert_eq!(mapped_kinds(&pool, &feed, &to).await, ["account", "member"]);
    assert_eq!(mapped_kinds(&pool, &feed, &fx.human).await, ["instance"]);

    let (status, card, _) = get(&state, &format!("/v1/profiles/{to}")).await;
    assert_eq!(status, StatusCode::OK, "{card}");
    assert_eq!(card["display_name"], "Mara L.");
    // The picture is not copied: the card names the object it was stored under, and the new
    // name's address serves it.
    let avatar = card["avatar_url"]
        .as_str()
        .expect("the card kept its picture");
    assert!(avatar.starts_with(&format!("/v1/avatars/{to}")), "{avatar}");
    let (status, _, bytes) = get(&state, avatar).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, PNG);
    let (status, market, _) = get(&state, &format!("/v1/sellers/{to}/market")).await;
    assert_eq!(status, StatusCode::OK, "{market}");
    assert_eq!(market["list_price_minor"], 4_900, "{market}");
    let (_, team, _) = get(&state, &format!("/v1/profiles/{}", fx.team)).await;
    assert_eq!(team["members"][0]["href"], format!("/@{to}"), "{team}");

    // The old name is gone on every read, and says nothing about why.
    let (status, old, _) = get(&state, &format!("/v1/handles/{}", fx.human)).await;
    assert_eq!(status, StatusCode::OK, "{old}");
    assert_eq!(old["state"], "retired", "{old}");
    let (status, _, body) = get(&state, &format!("/v1/profiles/{}", fx.human)).await;
    assert_eq!(
        status,
        StatusCode::GONE,
        "the card read answers like the page"
    );
    let body = String::from_utf8_lossy(&body);
    assert!(!body.contains("test rename"), "{body}");

    // The workspace's audit log names the rename, the operator and the note.
    let detail: Value = sqlx::query_scalar(
        "SELECT detail FROM workspace_audit
          WHERE workspace_id = $1 AND action = 'account.rename' AND target = $2",
    )
    .bind(&workspace)
    .bind(&account)
    .fetch_one(&pool)
    .await
    .expect("one account.rename row");
    assert_eq!(detail["from"], fx.human.as_str());
    assert_eq!(detail["to"], to.as_str());
    assert_eq!(detail["reason"], "test rename");
    assert_eq!(detail["operator"], "test operator");
    let actor: String = sqlx::query_scalar(
        "SELECT actor_kind || '/' || actor_id FROM workspace_audit
          WHERE workspace_id = $1 AND action = 'account.rename'",
    )
    .bind(&workspace)
    .fetch_one(&pool)
    .await
    .expect("the actor");
    assert_eq!(actor, "staff/cli:rename-seller");

    // A second run says so and writes nothing; the CLI prints this and exits 0.
    let again = rename_seller(&state, &fx.human, &to, "test rename", None, None, true)
        .await
        .expect("a second run is not a refusal");
    assert_eq!(
        again,
        Outcome::AlreadyDone {
            account_id: account
        }
    );
    assert!(again.render(&fx.human, &to).contains("already done"));
}

/// The creation key moves with the handle, so the corrected roster finds the same account, even
/// when it names another owner address (which is when the import has only the keys to go by); and
/// a stale roster that still names the old handle creates nothing under it.
#[tokio::test]
async fn the_corrected_roster_finds_the_renamed_seller_and_a_stale_one_is_skipped() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.clone().expect("a pool");
    let fx = listed(&state).await;
    let to = unique("nu-");
    let account = holder(&pool, &fx.human).await.expect("the seller");
    rename_seller(&state, &fx.human, &to, "test", None, None, true)
        .await
        .expect("the rename");

    let key: String = sqlx::query_scalar(
        "SELECT idempotency_key FROM workspace_account_request WHERE account_id = $1",
    )
    .bind(&account)
    .fetch_one(&pool)
    .await
    .expect("the creation record");
    assert_eq!(key, format!("roster:test-{}:{to}", fx.tag));

    let other_owner = format!("{}@example.test", unique("owner"));
    let corrected = fx.import(&state, &to, &other_owner).await;
    assert_eq!(corrected.problems(), 0, "{}", corrected.render());
    assert_ne!(corrected.workspace, Step::Create, "{}", corrected.render());
    assert_eq!(
        step(&corrected, &to).account,
        Step::Unchanged,
        "{}",
        corrected.render()
    );
    assert_eq!(holder(&pool, &to).await.as_deref(), Some(account.as_str()));

    let outdated = fx.import(&state, &fx.human, &fx.owner_email).await;
    assert!(
        matches!(step(&outdated, &fx.human).account, Step::Skipped(_)),
        "{}",
        outdated.render()
    );
    assert_eq!(
        holder(&pool, &fx.human).await,
        None,
        "a retired name is never created again"
    );
}

/// Every refusal writes nothing; the control at the end is the same seller renamed to a name
/// that only looks like its own old one.
#[tokio::test]
async fn each_refusal_writes_nothing_and_its_control_goes_through() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.clone().expect("a pool");
    let fx = listed(&state).await;
    let workspace = workspace_of(&pool, &holder(&pool, &fx.human).await.expect("the seller")).await;

    // The arguments.
    refused(
        rename_seller(&state, &fx.human, &fx.human, "test", None, None, true).await,
        "already the name",
    );
    refused(
        rename_seller(&state, &fx.human, "Not A Handle", "test", None, None, true).await,
        "not a claimable handle",
    );
    refused(
        rename_seller(&state, &fx.human, "dashboard", "test", None, None, true).await,
        "not a claimable handle",
    );
    refused(
        rename_seller(&state, &fx.human, &unique("nu-"), " ", None, None, true).await,
        "reason is required",
    );
    refused(
        rename_seller(
            &state,
            &unique("nobody-"),
            &unique("nu-"),
            "test",
            None,
            None,
            true,
        )
        .await,
        "no account holds",
    );

    // The new name.
    refused(
        rename_seller(&state, &fx.human, &fx.team, "test", None, None, true).await,
        "held by another account",
    );
    let gone = unique("gone-");
    sqlx::query("INSERT INTO handle_retirement (handle, reason) VALUES ($1, 'test')")
        .bind(&gone)
        .execute(&pool)
        .await
        .expect("a retirement");
    refused(
        rename_seller(&state, &fx.human, &gone, "test", None, None, true).await,
        "retired",
    );
    // `te-x` and `tex` fold to one skeleton: a look-alike of the team's handle.
    refused(
        rename_seller(
            &state,
            &fx.human,
            &fx.team.replace('-', ""),
            "test",
            None,
            None,
            true,
        )
        .await,
        &format!("reads as the held handle `{}`", fx.team),
    );
    let left = unique("left-");
    sqlx::query("INSERT INTO p_wallet.seller (handle) VALUES ($1)")
        .bind(&left)
        .execute(&pool)
        .await
        .expect("a stray tier row");
    refused(
        rename_seller(&state, &fx.human, &left, "test", None, None, true).await,
        "still has rows in p_wallet.seller",
    );
    let owed = unique("owed-");
    sqlx::query(
        "INSERT INTO ledger_account (key, kind, currency) VALUES ('seller:' || $1, 'liability', 'USD')",
    )
    .bind(&owed)
    .execute(&pool)
    .await
    .expect("a stray ledger account");
    refused(
        rename_seller(&state, &fx.human, &owed, "test", None, None, true).await,
        "still has rows in ledger_account",
    );
    // A name a Gauzy owner already maps a worker to: the mappings would point at whoever took it.
    let mapped = unique("mapped-");
    // One feed per workspace: the record below is written on it too.
    let feed = gauzy_maps(&pool, &workspace, &mapped).await;
    refused(
        rename_seller(&state, &fx.human, &mapped, "test", None, None, true).await,
        "still has rows in p_gauzy.employee_map",
    );

    // The seller: a workspace's page, a listing on sale.
    refused(
        rename_seller(&state, &fx.page, &unique("nu-"), "test", None, None, true).await,
        "workspace's page",
    );
    sqlx::query("UPDATE p_auction.listing SET paused = FALSE WHERE seller = $1")
        .bind(&fx.human)
        .execute(&pool)
        .await
        .expect("on sale");
    refused(
        rename_seller(&state, &fx.human, &unique("nu-"), "test", None, None, true).await,
        "on sale",
    );
    sqlx::query("UPDATE p_auction.listing SET paused = TRUE WHERE seller = $1")
        .bind(&fx.human)
        .execute(&pool)
        .await
        .expect("paused again");

    // The team: a member waiting for staff, filed under `{team}:{position}` and owned by the team.
    sqlx::query(
        "INSERT INTO p_moderation.submission
             (id, surface, subject_kind, subject_id, content, digest, state, subject_owner)
         VALUES ($1, 'profile.team_member', 'team_member', $2 || ':0', 'x', 'd', 'held', $2)",
    )
    .bind(unique("sub"))
    .bind(&fx.team)
    .execute(&pool)
    .await
    .expect("a held member");
    refused(
        rename_seller(&state, &fx.team, &unique("nu-"), "test", None, None, true).await,
        "waiting for staff review",
    );
    // And history, a ledger account first: not implied by any sale row.
    sqlx::query(
        "INSERT INTO ledger_account (key, kind, currency) VALUES ('seller:' || $1, 'liability', 'USD')",
    )
    .bind(&fx.team)
    .execute(&pool)
    .await
    .expect("the team's ledger account");
    refused(
        rename_seller(&state, &fx.team, &unique("nu-"), "test", None, None, true).await,
        "ledger_account: 1",
    );
    sqlx::query(
        "INSERT INTO p_ranks.tenure (seller, tag, market, ranked_since, last_claimed_at)
         VALUES ($1, 'rust', 'human', now(), now())",
    )
    .bind(&fx.team)
    .execute(&pool)
    .await
    .expect("a tenure row");
    refused(
        rename_seller(&state, &fx.team, &unique("nu-"), "test", None, None, true).await,
        "p_ranks.tenure: 1",
    );
    // A Gauzy record that names the team as the worker of another seller's time (as a team's
    // record names its member): its employee is found through the mapping the rename would move.
    gauzy_record(&pool, &feed, "member", &fx.team).await;
    refused(
        rename_seller(&state, &fx.team, &unique("nu-"), "test", None, None, true).await,
        "p_gauzy.record: 1",
    );

    // Waiting for staff, matched either way a review names a seller: by its subject (a bio, filed
    // under the handle with no owner) and by its owner (a link, filed under the link's id).
    let other = listed(&state).await;
    held_item(&pool, "profile.bio", &other.human, None).await;
    refused(
        rename_seller(
            &state,
            &other.human,
            &unique("nu-"),
            "test",
            None,
            None,
            true,
        )
        .await,
        "waiting for staff review",
    );
    held_item(&pool, "profile.link", &unique("link"), Some(&other.team)).await;
    refused(
        rename_seller(
            &state,
            &other.team,
            &unique("nu-"),
            "test",
            None,
            None,
            true,
        )
        .await,
        "waiting for staff review",
    );

    for (handle, what) in [
        (&fx.human, "the person"),
        (&fx.team, "the team"),
        (&fx.page, "the page"),
        (&other.human, "the other person"),
        (&other.team, "the other team"),
    ] {
        assert!(
            holder(&pool, handle).await.is_some(),
            "{what}: nothing written"
        );
    }

    // The control: the person, to a name that folds onto the person's own old handle. The old
    // handle is left out of the look-alike lookup, so this is not refused as a look-alike of
    // itself.
    let to = fx.human.replace('-', "");
    let renamed = rename_seller(&state, &fx.human, &to, "test", None, None, true).await;
    assert!(
        matches!(renamed, Ok(Outcome::Renamed { applied: true, .. })),
        "{renamed:?}"
    );
}

/// The new name goes through moderation as a claim's would: a screen hold files its review and
/// moves nothing, the waiting review refuses the next run even when the screen would pass, and so
/// does a person's rejection of it; a dry run files nothing, and the control is the same seller
/// renamed past a passing screen.
#[tokio::test]
async fn the_new_name_is_screened_like_a_claim() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.clone().expect("a pool");
    let fx = listed(&state).await;
    let strict = holding(&state);
    let reviews = |name: String| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*)::BIGINT FROM p_moderation.submission
                  WHERE surface = 'handle' AND subject_id = $1",
            )
            .bind(name)
            .fetch_one(&pool)
            .await
            .expect("reviews")
        }
    };

    let held = unique("nu-");
    let first = rename_seller(&strict, &fx.human, &held, "test", None, None, true).await;
    assert!(
        first
            .as_ref()
            .is_err_and(|why| why.contains("review is filed")),
        "{first:?}"
    );
    assert_eq!(
        reviews(held.clone()).await,
        1,
        "the hold is filed for staff"
    );
    assert!(
        holder(&pool, &fx.human).await.is_some(),
        "and nothing else moved"
    );
    assert_eq!(holder(&pool, &held).await, None);

    // A passing screen does not overrule a review: while it waits, and once a person said no.
    refused(
        rename_seller(&state, &fx.human, &held, "test", None, None, true).await,
        "has a handle review waiting for staff",
    );
    reject(&pool, &held).await;
    refused(
        rename_seller(&state, &fx.human, &held, "test", None, None, true).await,
        &format!("staff rejected `{held}` as a handle"),
    );
    assert_eq!(review_states(&pool, &held).await, ["rejected"]);

    let dry = unique("nu-");
    let try_dry = rename_seller(&strict, &fx.human, &dry, "test", None, None, false).await;
    assert!(try_dry.is_err(), "{try_dry:?}");
    assert_eq!(reviews(dry).await, 0, "a dry run files nothing");

    let to = unique("nu-");
    let renamed = rename_seller(&state, &fx.human, &to, "test", None, None, true).await;
    assert!(
        matches!(renamed, Ok(Outcome::Renamed { applied: true, .. })),
        "{renamed:?}"
    );
    assert_eq!(
        reviews(to).await,
        1,
        "the pass is recorded, as a claim's is"
    );
}

/// The history is read again just before the commit: money that lands for the seller while the
/// run is moving its rows (here, while the new name is screened) refuses the run, and the
/// rollback undoes everything it had done, the moderation pass included.
#[tokio::test]
async fn the_history_is_read_again_just_before_the_commit() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.clone().expect("a pool");
    let fx = listed(&state).await;
    let account = holder(&pool, &fx.human).await.expect("the seller");
    let meanwhile = state.clone().with_screen(
        Some(Arc::new(MoneyLandsMeanwhile {
            pool: pool.clone(),
            seller: fx.human.clone(),
            answer: Verdict::Pass,
            landed: AtomicBool::new(false),
        })),
        Some("test-policy".to_owned()),
    );
    let to = unique("nu-");
    refused(
        rename_seller(&meanwhile, &fx.human, &to, "test", None, None, true).await,
        "ledger_account: 1",
    );
    assert_eq!(
        holder(&pool, &fx.human).await.as_deref(),
        Some(account.as_str())
    );
    assert_eq!(holder(&pool, &to).await, None);
    let retired: i64 =
        sqlx::query_scalar("SELECT count(*)::BIGINT FROM handle_retirement WHERE handle = $1")
            .bind(&fx.human)
            .fetch_one(&pool)
            .await
            .expect("retirements");
    assert_eq!(retired, 0, "the old name is not retired");
    assert!(
        review_states(&pool, &to).await.is_empty(),
        "the pass was rolled back with the rest"
    );
}

/// `--staff-approve`: a hold the screen could not answer is approved as staff, with the command as
/// the decider and the operator's note as the reason, in the rename's transaction; a dry run says
/// so and writes nothing; a hold the screen judged, a person's rejection and somebody else's claim
/// still refuse.
#[tokio::test]
async fn staff_approve_takes_a_hold_nobody_judged_and_nothing_else() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.clone().expect("a pool");
    let fx = listed(&state).await;
    let account = holder(&pool, &fx.human).await.expect("the seller");
    let workspace = workspace_of(&pool, &account).await;
    let down = screen_down(&state);
    let note = "Test Reviewer: the seller asked for their own name";
    let staff = Some(StaffApproval { note });

    refused(
        rename_seller(
            &down,
            &fx.human,
            &unique("nu-"),
            "test",
            None,
            Some(StaffApproval { note: "  " }),
            true,
        )
        .await,
        "--approved-by is required",
    );

    // Without the flag, nothing changes: the outage hold is filed, and it refuses the next run.
    let to = unique("nu-");
    refused(
        rename_seller(&down, &fx.human, &to, "test", None, None, true).await,
        "its review is filed for staff",
    );
    refused(
        rename_seller(&down, &fx.human, &to, "test", None, None, true).await,
        "has a handle review waiting for staff",
    );
    assert_eq!(review_states(&pool, &to).await, ["held"]);

    // With it, a dry run says exactly what the run will do, and writes nothing.
    let dry = rename_seller(
        &down,
        &fx.human,
        &to,
        "test",
        Some("test operator"),
        staff,
        false,
    )
    .await
    .expect("a dry run of an approvable hold");
    let Outcome::Renamed {
        new_name,
        applied: false,
        moved,
        ..
    } = &dry
    else {
        panic!("a dry run: {dry:?}");
    };
    let approved = NewName::ApprovedByStaff {
        verdict: "unavailable".to_owned(),
        failure_class: Some("http_4xx".to_owned()),
    };
    assert_eq!(new_name, &approved);
    assert!(
        dry.render(&fx.human, &to)
            .contains("approved by staff as cli:rename-seller"),
        "{}",
        dry.render(&fx.human, &to)
    );
    assert_eq!(review_states(&pool, &to).await, ["held"], "nothing decided");
    assert_eq!(holder(&pool, &to).await, None, "nothing moved");

    // The run: the outage hold approved by staff and the seller renamed, in one transaction.
    let done = rename_seller(
        &down,
        &fx.human,
        &to,
        "test",
        Some("test operator"),
        staff,
        true,
    )
    .await
    .expect("approved and renamed");
    let Outcome::Renamed {
        new_name,
        applied: true,
        moved: moved_now,
        ..
    } = &done
    else {
        panic!("the run: {done:?}");
    };
    assert_eq!(new_name, &approved);
    assert_eq!(moved_now, moved, "the dry run's counts are the run's");
    assert_eq!(holder(&pool, &to).await.as_deref(), Some(account.as_str()));
    assert_eq!(
        review_states(&pool, &to).await,
        ["approved"],
        "the waiting review, decided; none filed over it"
    );
    let (decided_by, reason): (String, Option<String>) = sqlx::query_as(
        "SELECT r.decided_by, r.reason FROM p_moderation.review r
           JOIN p_moderation.submission s ON s.id = r.submission_id
          WHERE s.surface = 'handle' AND s.subject_id = $1",
    )
    .bind(&to)
    .fetch_one(&pool)
    .await
    .expect("the decision");
    assert_eq!(decided_by, "cli:rename-seller");
    assert_eq!(reason.as_deref(), Some(note));
    assert_eq!(
        approvals(&pool, &workspace, &to).await,
        1,
        "one approval, one row on the workspace's log"
    );
    let detail: Value = sqlx::query_scalar(
        "SELECT detail FROM workspace_audit
          WHERE workspace_id = $1 AND action = 'moderation.approve'
            AND actor_kind = 'staff' AND actor_id = 'cli:rename-seller'",
    )
    .bind(&workspace)
    .fetch_one(&pool)
    .await
    .expect("the approval on the workspace's log");
    assert_eq!(detail["reason"], note);
    assert_eq!(detail["subject_id"], to.as_str());
    assert!(detail["roster"].is_null(), "{detail}");

    // A hold the screen judged is a person's to decide: filed, and refused again while the screen
    // is down.
    let judged = unique("nu-");
    refused(
        rename_seller(
            &holding(&state),
            &fx.team,
            &judged,
            "test",
            None,
            staff,
            true,
        )
        .await,
        "judged",
    );
    assert_eq!(
        review_states(&pool, &judged).await,
        ["held"],
        "filed for staff"
    );
    refused(
        rename_seller(&down, &fx.team, &judged, "test", None, staff, true).await,
        "judged",
    );
    assert_eq!(review_states(&pool, &judged).await, ["held"]);

    // A person's rejection stands, flag or not.
    let rejected = unique("nu-");
    refused(
        rename_seller(&down, &fx.team, &rejected, "test", None, None, true).await,
        "its review is filed for staff",
    );
    reject(&pool, &rejected).await;
    refused(
        rename_seller(&down, &fx.team, &rejected, "test", None, staff, true).await,
        &format!("staff rejected `{rejected}` as a handle"),
    );

    // Somebody else's claim of the name, waiting for staff, is theirs.
    let claimed = unique("nu-");
    held_item(&pool, "handle", &claimed, None).await;
    refused(
        rename_seller(&down, &fx.team, &claimed, "test", None, staff, true).await,
        "has a handle review waiting for staff",
    );

    assert!(
        holder(&pool, &fx.team).await.is_some(),
        "the team kept its name"
    );
    for name in [&judged, &rejected, &claimed] {
        assert_eq!(holder(&pool, name).await, None);
    }
}

/// The order the runbook gives, on a name nobody filed before (the path where the run files the
/// hold itself): `--dry-run --staff-approve`, then `--staff-approve`. The dry run files, approves
/// and renames in a transaction it rolls back, so it leaves no review and no audit row; the run
/// files the hold, approves it as staff and renames, with the approval on the workspace's log
/// exactly once; and a third run writes nothing.
#[tokio::test]
async fn staff_approve_in_the_production_order_on_a_name_nobody_filed() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.clone().expect("a pool");
    let fx = listed(&state).await;
    let account = holder(&pool, &fx.human).await.expect("the seller");
    let workspace = workspace_of(&pool, &account).await;
    let down = screen_down(&state);
    let note = "Test Reviewer: the seller asked for their own name";
    let staff = Some(StaffApproval { note });
    let to = unique("nu-");
    assert!(
        review_states(&pool, &to).await.is_empty(),
        "no earlier hold"
    );
    let approved = NewName::ApprovedByStaff {
        verdict: "unavailable".to_owned(),
        failure_class: Some("http_4xx".to_owned()),
    };

    let dry = rename_seller(
        &down,
        &fx.human,
        &to,
        "test",
        Some("test operator"),
        staff,
        false,
    )
    .await
    .expect("a dry run with the flag, on a name nobody filed");
    let Outcome::Renamed {
        new_name,
        applied: false,
        moved,
        ..
    } = &dry
    else {
        panic!("a dry run: {dry:?}");
    };
    assert_eq!(new_name, &approved);
    assert!(
        review_states(&pool, &to).await.is_empty(),
        "the dry run's hold went with its rollback"
    );
    assert_eq!(approvals(&pool, &workspace, &to).await, 0);
    assert_eq!(holder(&pool, &to).await, None, "nothing moved");

    let done = rename_seller(
        &down,
        &fx.human,
        &to,
        "test",
        Some("test operator"),
        staff,
        true,
    )
    .await
    .expect("filed, approved and renamed");
    let Outcome::Renamed {
        new_name,
        applied: true,
        moved: moved_now,
        ..
    } = &done
    else {
        panic!("the run: {done:?}");
    };
    assert_eq!(new_name, &approved);
    assert_eq!(moved_now, moved, "the dry run's counts are the run's");
    let said = done.render(&fx.human, &to);
    assert!(said.contains("(unavailable, http_4xx)"), "{said}");
    assert_eq!(holder(&pool, &to).await.as_deref(), Some(account.as_str()));
    assert_eq!(
        review_states(&pool, &to).await,
        ["approved"],
        "one review, the run's own hold, decided"
    );
    assert_eq!(
        filed_classes(&pool, &to).await,
        [Some("http_4xx".to_owned())]
    );
    assert_eq!(
        deciders(&pool, &to).await,
        [Some("cli:rename-seller".to_owned())]
    );
    assert_eq!(
        approvals(&pool, &workspace, &to).await,
        1,
        "the approval is on the workspace's log exactly once"
    );

    let again = rename_seller(&down, &fx.human, &to, "test", None, staff, true)
        .await
        .expect("a third run is not a refusal");
    assert_eq!(
        again,
        Outcome::AlreadyDone {
            account_id: account
        }
    );
    assert_eq!(review_states(&pool, &to).await, ["approved"]);
    assert_eq!(
        approvals(&pool, &workspace, &to).await,
        1,
        "and writes none"
    );
}

/// The re-screen path: a hold an earlier run filed is asked of the screen again, and the run
/// reports the screen's answer now (`timeout`), not the class the hold was filed with
/// (`http_4xx`), which its review keeps.
#[tokio::test]
async fn staff_approve_reports_why_the_screen_cannot_answer_now() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.clone().expect("a pool");
    let fx = listed(&state).await;
    let account = holder(&pool, &fx.human).await.expect("the seller");
    let workspace = workspace_of(&pool, &account).await;
    let staff = Some(StaffApproval {
        note: "Test Reviewer: the seller asked for their own name",
    });
    let to = unique("nu-");
    refused(
        rename_seller(
            &screen_down(&state),
            &fx.human,
            &to,
            "test",
            None,
            None,
            true,
        )
        .await,
        "its review is filed for staff",
    );
    assert_eq!(
        filed_classes(&pool, &to).await,
        [Some("http_4xx".to_owned())]
    );

    let timing_out = screen_down_with(&state, FailureClass::Timeout);
    let now = NewName::ApprovedByStaff {
        verdict: "unavailable".to_owned(),
        failure_class: Some("timeout".to_owned()),
    };
    for apply in [false, true] {
        let run = rename_seller(&timing_out, &fx.human, &to, "test", None, staff, apply)
            .await
            .expect("the earlier hold, approved");
        let Outcome::Renamed {
            new_name, applied, ..
        } = &run
        else {
            panic!("a rename: {run:?}");
        };
        assert_eq!(*applied, apply);
        assert_eq!(new_name, &now, "dry run: {}", !apply);
        let said = run.render(&fx.human, &to);
        assert!(said.contains("(unavailable, timeout)"), "{said}");
        assert!(!said.contains("http_4xx"), "{said}");
    }
    assert_eq!(
        review_states(&pool, &to).await,
        ["approved"],
        "the earlier hold, decided; none filed over it"
    );
    assert_eq!(
        filed_classes(&pool, &to).await,
        [Some("http_4xx".to_owned())],
        "the review keeps the class it was filed with"
    );
    assert_eq!(approvals(&pool, &workspace, &to).await, 1);
}

/// The approval is in the rename's transaction: when a later step refuses the run (money lands
/// for the seller while the new name is screened, and the history read just before the commit
/// finds it), the approval is rolled back with the move. A hold the run filed itself is gone with
/// it; a hold an earlier run filed waits for staff again, undecided; and the workspace's log has
/// no approval.
#[tokio::test]
async fn a_staff_approval_is_undone_when_a_later_step_fails() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.clone().expect("a pool");
    let fx = listed(&state).await;
    let account = holder(&pool, &fx.human).await.expect("the seller");
    let workspace = workspace_of(&pool, &account).await;
    let staff = Some(StaffApproval {
        note: "Test Reviewer: approved for the test",
    });
    let down_while_money_lands = |seller: &str| {
        state.clone().with_screen(
            Some(Arc::new(MoneyLandsMeanwhile {
                pool: pool.clone(),
                seller: seller.to_owned(),
                answer: Verdict::Unavailable {
                    class: FailureClass::Http4xx,
                },
                landed: AtomicBool::new(false),
            })),
            Some("test-policy".to_owned()),
        )
    };

    // A name nobody filed: the run files the hold, approves it, moves the rows, and is refused.
    let fresh = unique("nu-");
    refused(
        rename_seller(
            &down_while_money_lands(&fx.human),
            &fx.human,
            &fresh,
            "test",
            None,
            staff,
            true,
        )
        .await,
        "ledger_account: 1",
    );
    assert!(
        review_states(&pool, &fresh).await.is_empty(),
        "the hold the run filed went with the rollback, its approval too"
    );
    assert_eq!(approvals(&pool, &workspace, &fresh).await, 0);

    // A name an earlier run filed: its review is approved, then the run is refused, and the review
    // waits for staff again.
    let filed = unique("nu-");
    refused(
        rename_seller(
            &screen_down(&state),
            &fx.team,
            &filed,
            "test",
            None,
            None,
            true,
        )
        .await,
        "its review is filed for staff",
    );
    refused(
        rename_seller(
            &down_while_money_lands(&fx.team),
            &fx.team,
            &filed,
            "test",
            None,
            staff,
            true,
        )
        .await,
        "ledger_account: 1",
    );
    assert_eq!(review_states(&pool, &filed).await, ["held"], "undecided");
    assert_eq!(deciders(&pool, &filed).await, [None]);
    assert_eq!(approvals(&pool, &workspace, &filed).await, 0);

    for (seller, name) in [(&fx.human, &fresh), (&fx.team, &filed)] {
        assert!(
            holder(&pool, seller).await.is_some(),
            "{seller} kept its name"
        );
        assert_eq!(holder(&pool, name).await, None);
        let retired: i64 =
            sqlx::query_scalar("SELECT count(*)::BIGINT FROM handle_retirement WHERE handle = $1")
                .bind(seller)
                .fetch_one(&pool)
                .await
                .expect("retirements");
        assert_eq!(retired, 0, "{seller} is not retired");
    }
}

/// A Gauzy record names its worker by the seller's own handle (`account`) or by a member's
/// (`member`, in `each_refusal_writes_nothing_and_its_control_goes_through`): either is history,
/// and either keeps a new name from being free. An `instance` ref is a usage report's own name,
/// which may spell a handle and is not one: it refuses nothing, and the rename does not move it.
#[tokio::test]
async fn a_gauzy_worker_is_an_account_or_a_member_and_never_an_instance() {
    let Some(state) = app_state().await else {
        return;
    };
    let pool = state.pool.clone().expect("a pool");
    let fx = listed(&state).await;
    let workspace = workspace_of(&pool, &holder(&pool, &fx.human).await.expect("the seller")).await;
    let feed = gauzy_connection(&pool, &workspace).await;

    gauzy_record(&pool, &feed, "account", &fx.human).await;
    refused(
        rename_seller(&state, &fx.human, &unique("nu-"), "test", None, None, true).await,
        "p_gauzy.record: 1",
    );
    let taken = unique("nu-");
    gauzy_record(&pool, &feed, "account", &taken).await;
    refused(
        rename_seller(&state, &fx.team, &taken, "test", None, None, true).await,
        "still has rows in p_gauzy.record",
    );

    // The control: instance refs that spell the team's handle and the new name.
    let to = unique("nu-");
    gauzy_record(&pool, &feed, "instance", &fx.team).await;
    gauzy_record(&pool, &feed, "instance", &to).await;
    let renamed = rename_seller(&state, &fx.team, &to, "test", None, None, true).await;
    assert!(
        matches!(renamed, Ok(Outcome::Renamed { applied: true, .. })),
        "{renamed:?}"
    );
    let instances: Vec<String> = sqlx::query_scalar(
        "SELECT worker_ref FROM p_gauzy.record
          WHERE connection_id = $1 AND worker_kind = 'instance' ORDER BY worker_ref",
    )
    .bind(&feed)
    .fetch_all(&pool)
    .await
    .expect("records");
    let mut expected = vec![fx.team.clone(), to.clone()];
    expected.sort();
    assert_eq!(instances, expected, "an instance ref is not moved");
}
