// SPDX-License-Identifier: Apache-2.0
//! `ever-now-admin staging …` (spec 034 FR-012a, spec 045) against real Postgres, the fake rail and
//! the assembled router: the two acts a TEST environment needs staff to do because it has no
//! owner.
//!
//! What is held here, for the take-over:
//!
//! - a roster the import listed is paused and cannot be bought; after `take-over` its owner's
//!   acceptance is on record, the workspace holds a payee of its own, every account is routed to
//!   it, every listing is on sale — and the import's own `--resume`, which needs exactly those
//!   things, is no longer refused;
//! - every row it wrote is on the workspace's audit log as STAFF's act, with the routes' own
//!   actions, and none as the owner's session;
//! - a second run, and a dry run, write nothing;
//! - a production database, the wrong database and a process holding a live payment key are
//!   refused before anything is read or written, and a request that cannot be honoured writes
//!   nothing either;
//! - an account its workspace deactivated is routed and left paused.
//!
//! And for the credential: one that works for what it was scoped to and nothing else, refused on
//! production, refused twice under one name until `--rotate`.
//!
//! Every "nothing was written" is a comparison of everything the command can write, before and
//! after, with a run that does write beside it: a snapshot that never moves proves nothing.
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
use std::sync::atomic::{AtomicU64, Ordering};

use axum::{
    body::Body,
    http::{Request as HttpRequest, StatusCode},
};
use ever_now_api::roster::run::{self, ImageSource, Options, Step};
use ever_now_api::roster::{DEFAULT_AVATAR_HOSTS, Roster};
use ever_now_api::staging::take_over::{self, Did, Listing, TakeOver, take_over, take_over_on};
use ever_now_api::staging::{StagingError, credential};
use ever_now_api::{AppState, plugins, router};
use ever_now_auth::{create_session, issue_login, verify_login};
use ever_now_db::{PgPool, apply as apply_migrations, connect};
use ever_now_moderation_api::fake::FixedScreen;
use ever_now_plugin_payments_fake::FakeRail;
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use sqlx::{Acquire as _, Row as _};
use time::OffsetDateTime;
use tower::ServiceExt as _;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the production \
             refusal of a staff act is a safety property and must not be skipped silently"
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

/// A state with the fake rail, as a test environment has a rail, and a screen that passes. The
/// rail is returned too: its onboarding is finished by the test, as a person would at the rail.
async fn app_state() -> Option<(AppState, Arc<FakeRail>)> {
    let rail = Arc::new(FakeRail::new());
    let state = AppState::new(Hub::new())
        .with_pool(pool().await?)
        .with_checkout(ever_now_checkout::CheckoutDeps {
            backend: Arc::new(ever_now_checkout::backend::FakeBackend::new(Arc::clone(
                &rail,
            ))),
            scope: ever_now_plugin_host::MoneyScope::from_parts(None, None).expect("scope"),
            web_url: "http://web.test".to_owned(),
        })
        .with_screen(
            Some(Arc::new(FixedScreen::pass())),
            Some("test-policy".to_owned()),
        );
    Some((state, rail))
}

async fn current_database(pool: &PgPool) -> String {
    sqlx::query_scalar("SELECT current_database()")
        .fetch_one(pool)
        .await
        .expect("current_database")
}

async fn call(
    state: &AppState,
    method: &str,
    path: &str,
    header: (&str, &str),
    body: Option<Value>,
) -> (StatusCode, Value, String) {
    let builder = HttpRequest::builder()
        .method(method)
        .uri(path)
        .header(header.0, header.1);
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
        .expect("the router answers");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("a body");
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let value = serde_json::from_str(&text).unwrap_or(Value::Null);
    (status, value, text)
}

// ── the take-over ─────────────────────────────────────────────────────────────

/// The import fetches no picture here: the fixture's sellers have none.
struct NoPictures;

impl ImageSource for NoPictures {
    fn fetch<'a>(
        &'a self,
        _url: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, String>> + Send + 'a>> {
        Box::pin(async { Err("this roster has no pictures".to_owned()) })
    }
}

/// A provider the import listed: a person and an agent, each with a card and a fixed price, under
/// a workspace whose owner has accepted nothing and signed in to nothing.
struct Provider {
    roster: Value,
    owner_email: String,
    workspace_id: String,
    page: String,
    human: String,
    agent: String,
}

impl Provider {
    fn options(&self, pause: Option<bool>) -> Options {
        Options {
            owner_email: self.owner_email.clone(),
            dry_run: false,
            avatar_hosts: DEFAULT_AVATAR_HOSTS
                .iter()
                .map(|host| (*host).to_owned())
                .collect(),
            digest: "test-digest".to_owned(),
            pause,
            staff_approve: None,
        }
    }

    fn parsed(&self) -> Roster {
        Roster::parse(&self.roster.to_string()).expect("the fixture roster parses")
    }

    fn handles(&self) -> [&str; 2] {
        [self.human.as_str(), self.agent.as_str()]
    }

    fn request(&self, database: &str) -> take_over::Request {
        take_over::Request {
            confirm_database: database.to_owned(),
            workspace: self.workspace_id.clone(),
            country: "US".to_owned(),
            resume: true,
            dry_run: false,
        }
    }
}

async fn provider(state: &AppState) -> Provider {
    // Letters only after the label, so no two handles can fold to one confusable skeleton.
    let tag = unique("s")
        .replace('0', "a")
        .replace('1', "b")
        .replace('5', "c")
        .replace('3', "d");
    let human = format!("hu-{tag}");
    let agent = format!("ag-{tag}");
    let page = format!("pg-{tag}");
    let listing = |minor: i64| json!({"currency": "USD", "hourly_rate_minor": minor, "block_hours": [10, 20, 40]});
    let roster = json!({
        "version": 1,
        "roster": format!("staging-{tag}"),
        "workspace": {"name": format!("Staging {tag}"), "handle": page},
        "sellers": [
            {
                "handle": human, "kind": "human", "display_name": "Mara L.",
                "tagline": "Full Stack Engineer",
                "bio": "Lead full-stack engineer based in Bulgaria.",
                "skills": ["JavaScript", "Node.js"],
                "listing": listing(4_900),
            },
            {
                "handle": agent, "kind": "agent", "display_name": "Quill Archer",
                "tagline": "Virtual Senior Full Stack Engineer",
                "bio": "Builds the screen and the API behind it.",
                "skills": ["TypeScript", "React"],
                "model_info": "Claude Code",
                "operated": true, "automated": false,
                "links": [
                    {"kind": "operating_org", "url": "https://ever.tech", "label": "Ever Tech"},
                ],
                "listing": listing(2_900),
            },
        ],
    });
    let mut made = Provider {
        roster,
        owner_email: format!("{}@example.test", unique("owner")),
        workspace_id: String::new(),
        page,
        human,
        agent,
    };
    let report = run::import(state, &made.parsed(), &made.options(None), &NoPictures)
        .await
        .expect("the import runs");
    assert!(report.is_complete(), "{}", report.render());
    made.workspace_id = report.workspace_id.expect("a workspace");
    made
}

async fn is_paused(state: &AppState, handle: &str) -> bool {
    let (status, market, text) = call(
        state,
        "GET",
        &format!("/v1/sellers/{handle}/market"),
        ("accept", "application/json"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    market["paused"]
        .as_bool()
        .expect("the market says whether it is paused")
}

/// A signed-in buyer asks for one block of `seller`'s time on the direct lane; the answer's text.
async fn try_to_buy(state: &AppState, seller: &str) -> String {
    let pool = state.pool.as_ref().expect("a pool");
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    let (buyer, _) = ever_now_auth::find_or_create_account(
        &mut tx,
        &format!("{}@example.test", unique("buyer")),
    )
    .await
    .expect("a buyer");
    let session = create_session(&mut tx, &buyer.id, now)
        .await
        .expect("a session");
    tx.commit().await.expect("commit");
    let (_, _, text) = call(
        state,
        "POST",
        &format!("/v1/sellers/{seller}/purchases"),
        ("x-ever-now-session", &session.raw),
        Some(json!({"offer": "block", "idempotency_key": unique("buy")})),
    )
    .await;
    text
}

/// Everything a take-over can write for one workspace, as comparable text: the acceptance, the
/// membership, the audit log, the listings' pauses, the outbox's listing events, and — from the
/// rail's own store — the payees it holds and each account's route.
async fn snapshot(state: &AppState, provider: &Provider) -> String {
    let pool = state.pool.as_ref().expect("a pool");
    let mut out = Vec::new();
    for (label, sql) in [
        (
            "workspace",
            "SELECT concat_ws('|', tos_version, tos_accepted_at::TEXT) FROM workspace WHERE id = $1",
        ),
        (
            "members",
            "SELECT string_agg(concat_ws(':', role, accepted_at::TEXT), ',' ORDER BY account_id)
               FROM workspace_member WHERE workspace_id = $1",
        ),
        (
            "audit",
            "SELECT count(*)::TEXT FROM workspace_audit WHERE workspace_id = $1",
        ),
        (
            "events",
            "SELECT count(*)::TEXT FROM ever_now_outbox o
               JOIN account a ON o.topic = 'seller/' || a.handle
              WHERE a.workspace_id = $1 AND o.event_type = 'listing.updated'",
        ),
        (
            "listings",
            "SELECT string_agg(concat_ws(':', l.seller, l.paused::TEXT, l.updated_at::TEXT), ',' ORDER BY l.seller)
               FROM p_auction.listing l JOIN account a ON a.handle = l.seller
              WHERE a.workspace_id = $1",
        ),
    ] {
        let text: Option<String> = sqlx::query_scalar(sql)
            .bind(&provider.workspace_id)
            .fetch_one(pool)
            .await
            .unwrap_or_else(|error| panic!("{label}: {error}"));
        out.push(format!("{label}: {}", text.unwrap_or_default()));
    }
    let deps = state.checkout.as_ref().expect("a rail");
    let entity = deps.scope.platform_entity.clone();
    let mut conn = pool.acquire().await.expect("a connection");
    let held = deps
        .backend
        .workspace_payees(&mut conn, &entity, &provider.workspace_id)
        .await
        .expect("payees");
    out.push(format!("payees: {}", held.len()));
    for handle in provider.handles() {
        let account = ever_now_auth::account_by_handle(&mut conn, handle)
            .await
            .expect("read")
            .expect("the account");
        let route = deps
            .backend
            .account_route(&mut conn, &entity, &account.id)
            .await
            .expect("a route read");
        out.push(format!(
            "route {handle}: {}",
            route.map_or_else(String::new, |r| r.id)
        ));
    }
    out.join("\n")
}

/// The audit rows of one action: (actor kind, actor id, target, detail).
async fn audited(
    pool: &PgPool,
    workspace_id: &str,
    action: &str,
) -> Vec<(String, String, Option<String>, Value)> {
    sqlx::query(
        "SELECT actor_kind, actor_id, target, detail FROM workspace_audit
          WHERE workspace_id = $1 AND action = $2 ORDER BY at, target",
    )
    .bind(workspace_id)
    .bind(action)
    .fetch_all(pool)
    .await
    .expect("audit rows")
    .iter()
    .map(|row| {
        (
            row.get("actor_kind"),
            row.get("actor_id"),
            row.get("target"),
            row.get("detail"),
        )
    })
    .collect()
}

/// The `listing.updated` events published about `handle`, oldest first.
async fn listing_events(pool: &PgPool, handle: &str) -> Vec<Value> {
    sqlx::query_scalar(
        "SELECT data FROM ever_now_outbox
          WHERE topic = $1 AND event_type = 'listing.updated' ORDER BY id",
    )
    .bind(format!("seller/{handle}"))
    .fetch_all(pool)
    .await
    .expect("events")
}

fn no_environment() -> Vec<(String, String)> {
    vec![("STRIPE_SECRET_KEY".to_owned(), "sk_test_x".to_owned())]
}

fn line<'a>(report: &'a TakeOver, handle: &str) -> &'a take_over::AccountLine {
    report
        .accounts
        .iter()
        .find(|account| account.handle.as_deref() == Some(handle))
        .unwrap_or_else(|| panic!("no line for {handle}"))
}

/// The whole reason for the command: what the import listed can be bought after it, and could not
/// before; and the import's own `--resume` agrees.
#[tokio::test]
async fn a_take_over_puts_an_imported_roster_on_sale() {
    let Some((state, rail)) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool").clone();
    let database = current_database(&pool).await;
    let made = provider(&state).await;

    // As the import leaves it: listed, paused, and not for sale by any flag.
    for handle in made.handles() {
        assert!(is_paused(&state, handle).await, "{handle}");
    }
    let refusal = try_to_buy(&state, &made.human).await;
    assert!(refusal.contains("not selling right now"), "{refusal}");
    let refused = run::import(
        &state,
        &made.parsed(),
        &made.options(Some(false)),
        &NoPictures,
    )
    .await
    .expect_err("--resume before anybody has accepted the terms");
    assert!(refused.contains("seller terms"), "{refused}");

    let mut listed = std::collections::HashMap::new();
    for handle in made.handles() {
        listed.insert(handle, listing_events(&pool, handle).await.len());
    }

    // A dry run says what the run would do, and does none of it.
    let before = snapshot(&state, &made).await;
    let mut dry = made.request(&database);
    dry.dry_run = true;
    let would = take_over(&state, &dry, no_environment())
        .await
        .expect("a dry run");
    assert!(would.dry_run);
    assert_eq!(
        (&would.membership, &would.terms, &would.payee.step),
        (&Did::Would, &Did::Would, &Did::Would)
    );
    assert!(would.payee.id.is_none() && would.payee.onboarding_url.is_none());
    assert_eq!(would.accounts.len(), 2);
    for account in &would.accounts {
        assert_eq!(account.route, Did::Would);
        assert_eq!(account.listing, Listing::WouldResume);
    }
    assert_eq!(would.changes(), 0);
    assert!(would.render().contains("DRY RUN"), "{}", would.render());
    // The one thing a dry run asks the rail: could it onboard a payee? Read, never written — the
    // fake rail holds no payee afterwards, which the snapshot below would show.
    let read = would.rail.as_ref().expect("a dry run reads the rail");
    assert_eq!(read.mode, Some("test"));
    assert_eq!(read.can_onboard, Some(true));
    assert_eq!(rail.payee_count(), 0, "and reading created no payee");
    assert!(
        would
            .render()
            .contains("TEST key. Can it onboard a payee: yes"),
        "{}",
        would.render()
    );
    assert_eq!(
        snapshot(&state, &made).await,
        before,
        "a dry run writes nothing"
    );

    // The take-over.
    let done = take_over(&state, &made.request(&database), no_environment())
        .await
        .expect("a take-over on a test database");
    assert_eq!(done.workspace_id, made.workspace_id);
    assert!(
        done.rail.is_none(),
        "a run that writes finds out by doing it"
    );
    assert!(!done.render().contains("Can it onboard a payee"));
    assert_eq!(
        (&done.membership, &done.terms, &done.payee.step),
        (&Did::Done, &Did::Done, &Did::Done)
    );
    assert_eq!(done.tos_version, ever_now_checkout::LEGAL_VERSIONS.tos);
    let payee_id = done.payee.id.clone().expect("a payee");
    // Nothing is invented about the payee: the rail has not been walked, so it cannot receive, and
    // the link to walk is printed.
    assert!(!done.payee.can_receive);
    let link = done.payee.onboarding_url.clone().expect("the rail's link");
    assert!(link.starts_with("https://connect.fake.invalid/onboard/"));
    for handle in made.handles() {
        let account = line(&done, handle);
        assert_eq!(account.route, Did::Done, "{handle}");
        assert_eq!(account.listing, Listing::Resumed, "{handle}");
        assert!(!is_paused(&state, handle).await, "{handle}");
        // The resume is the route's own write: whoever follows this seller's listing is told.
        let events = listing_events(&pool, handle).await;
        assert_eq!(
            events.len(),
            listed[handle] + 1,
            "one listing.updated for the resume: {events:?}"
        );
        let last = events.last().expect("an event").to_string();
        assert!(last.contains(r#""paused":false"#), "{last}");
    }
    assert_eq!(done.selling(), 2);
    assert_eq!(done.changes(), 7, "{}", done.render());
    let said = done.render();
    assert!(
        said.contains("CANNOT RECEIVE YET") && said.contains(&link),
        "{said}"
    );
    assert!(
        !said.contains(&made.owner_email) && !said.contains('@'),
        "the report names the owner by account id, never by address: {said}"
    );

    // On record as the accept route records it …
    let row = sqlx::query("SELECT tos_version, tos_accepted_at FROM workspace WHERE id = $1")
        .bind(&made.workspace_id)
        .fetch_one(&pool)
        .await
        .expect("the workspace");
    assert_eq!(
        row.get::<Option<String>, _>("tos_version").as_deref(),
        Some(ever_now_checkout::LEGAL_VERSIONS.tos)
    );
    assert!(
        row.get::<Option<OffsetDateTime>, _>("tos_accepted_at")
            .is_some()
    );
    // … and audited as what it was: staff's act, for the owner, on this database. Not one row of
    // it says the owner did it.
    let accept = audited(&pool, &made.workspace_id, "member.accept").await;
    assert_eq!(accept.len(), 1);
    let (kind, actor, target, detail) = &accept[0];
    assert_eq!((kind.as_str(), actor.as_str()), ("staff", take_over::ACTOR));
    assert_eq!(target.as_deref(), Some(done.owner_account_id.as_str()));
    assert_eq!(detail["role"], "owner");
    assert_eq!(detail["tos_version"], ever_now_checkout::LEGAL_VERSIONS.tos);
    assert_eq!(detail["on_behalf_of"], done.owner_account_id);
    assert_eq!(detail["environment"], database);
    let onboard = audited(&pool, &made.workspace_id, "payee.onboard").await;
    assert_eq!(onboard.len(), 1);
    assert_eq!(onboard[0].2.as_deref(), Some(payee_id.as_str()));
    assert_eq!(onboard[0].3["kind"], "own");
    assert_eq!(onboard[0].3["country"], "US");
    let routed = audited(&pool, &made.workspace_id, "account.payee").await;
    assert_eq!(routed.len(), 2);
    assert!(routed.iter().all(|row| row.3["payee_id"] == payee_id));
    assert_eq!(
        audited(&pool, &made.workspace_id, "account.resume")
            .await
            .len(),
        2
    );
    let by_owner: i64 = sqlx::query_scalar(
        "SELECT count(*)::BIGINT FROM workspace_audit
          WHERE workspace_id = $1 AND actor_kind <> 'staff'",
    )
    .bind(&made.workspace_id)
    .fetch_one(&pool)
    .await
    .expect("count");
    assert_eq!(
        by_owner, 0,
        "nothing on this log is anybody's act but staff's"
    );

    // The workspace holds the payee as its own, and the console's read shows it to a credential.
    let deps = state.checkout.as_ref().expect("a rail");
    let entity = deps.scope.platform_entity.clone();
    let mut conn = pool.acquire().await.expect("a connection");
    let held = deps
        .backend
        .workspace_payees(&mut conn, &entity, &made.workspace_id)
        .await
        .expect("payees");
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].routed_accounts, 2);
    assert_eq!(held[0].holder_account_id, done.owner_account_id);
    drop(conn);

    // What stopped a buyer no longer does: whatever answers now (this test's buyer has no payment
    // instrument), it is not the pause.
    let answer = try_to_buy(&state, &made.human).await;
    assert!(!answer.contains("not selling right now"), "{answer}");
    // And the import's own `--resume`, which wants accepted terms and a routed payee, finds both
    // and has nothing left to do.
    let resumed = run::import(
        &state,
        &made.parsed(),
        &made.options(Some(false)),
        &NoPictures,
    )
    .await
    .expect("--resume after the take-over");
    assert_eq!(resumed.changes(), 0, "{}", resumed.render());
    assert!(
        resumed
            .sellers
            .iter()
            .all(|seller| seller.selling == Some(true))
    );
    assert_eq!(resumed.sellers[0].listing, Step::Unchanged);

    // A second run changes nothing and writes no audit row; while the payee cannot receive it
    // hands out a fresh link to the same payee.
    let before = snapshot(&state, &made).await;
    let again = take_over(&state, &made.request(&database), no_environment())
        .await
        .expect("a second run");
    assert_eq!(again.changes(), 0, "{}", again.render());
    assert_eq!(
        (&again.membership, &again.terms, &again.payee.step),
        (&Did::Already, &Did::Already, &Did::Already)
    );
    assert_eq!(again.payee.id.as_deref(), Some(payee_id.as_str()));
    assert!(again.payee.onboarding_url.is_some());
    for account in &again.accounts {
        assert_eq!(account.route, Did::Already);
        assert_eq!(account.listing, Listing::Selling);
    }
    assert_eq!(snapshot(&state, &made).await, before);

    // Once somebody has walked the rail's onboarding, the report says so and prints no link.
    let position = link.rsplit('/').next().expect("a position");
    assert!(rail.complete_onboarding(position));
    let ready = take_over(&state, &made.request(&database), no_environment())
        .await
        .expect("a third run");
    assert!(ready.payee.can_receive, "{}", ready.render());
    assert!(ready.payee.onboarding_url.is_none());
    assert!(ready.render().contains("payee standing: can receive"));
}

/// The guard: production, the wrong database and a live payment key are each refused before a
/// workspace is read, a rail is called or a row is written — and the control does all three.
#[tokio::test]
async fn a_take_over_is_refused_on_production_on_the_wrong_database_and_with_a_live_key() {
    let Some((state, _rail)) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool").clone();
    let database = current_database(&pool).await;
    let made = provider(&state).await;
    let before = snapshot(&state, &made).await;

    // This connection is to production, and the operator said so: still refused.
    for production in ["ever_now_prod", "ever_now_live"] {
        let refused = take_over_on(
            &state,
            production,
            &made.request(production),
            no_environment(),
        )
        .await
        .expect_err("production is taken over by its owner");
        let StagingError::Refused(reason) = &refused else {
            panic!("refused for the wrong reason: {refused}");
        };
        assert!(
            reason.to_string().starts_with(&format!(
                "refusing to take over: `{production}` names a production database."
            )),
            "{reason}"
        );
        assert!(refused.wrote_nothing());
    }
    // The wrong connection: the operator named a database this is not.
    let refused = take_over(
        &state,
        &made.request("ever_now_somewhere_else"),
        no_environment(),
    )
    .await
    .expect_err("a database the operator did not name");
    assert!(
        refused
            .to_string()
            .contains(&format!("this connection is to `{database}`")),
        "{refused}"
    );
    // A process that holds a live payment key is not a test environment, whatever its database is
    // called. The variable is named; its value is not.
    let live = vec![(
        "STRIPE_SECRET_KEY".to_owned(),
        "sk_live_DO_NOT_PRINT".to_owned(),
    )];
    let refused = take_over(&state, &made.request(&database), live)
        .await
        .expect_err("a live key");
    assert!(matches!(refused, StagingError::Refused(_)), "{refused}");
    assert!(
        refused.to_string().contains("`STRIPE_SECRET_KEY`")
            && !refused.to_string().contains("DO_NOT_PRINT"),
        "{refused}"
    );
    assert_eq!(
        snapshot(&state, &made).await,
        before,
        "no refusal wrote anything"
    );
    for handle in made.handles() {
        assert!(is_paused(&state, handle).await);
    }

    // The control: the same request, the right name, test keys.
    take_over(&state, &made.request(&database), no_environment())
        .await
        .expect("a test database is taken over");
    assert_ne!(snapshot(&state, &made).await, before);
}

/// A request that cannot be honoured writes nothing: no such workspace, a suspended one, a
/// process with no rail, a country that is not one, and a rail that refuses to onboard a payee.
#[tokio::test]
async fn a_take_over_that_cannot_be_honoured_writes_nothing() {
    let Some((state, rail)) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool").clone();
    let database = current_database(&pool).await;
    let made = provider(&state).await;
    let before = snapshot(&state, &made).await;
    let invalid = |error: &StagingError| {
        assert!(
            matches!(error, StagingError::Invalid(_)) && error.wrote_nothing(),
            "{error}"
        );
    };

    let mut nowhere = made.request(&database);
    nowhere.workspace = "no-such-provider".to_owned();
    let refused = take_over(&state, &nowhere, no_environment())
        .await
        .expect_err("no such workspace");
    invalid(&refused);
    assert!(refused.to_string().contains("no workspace"), "{refused}");

    let mut bad_country = made.request(&database);
    bad_country.country = "USA".to_owned();
    invalid(
        &take_over(&state, &bad_country, no_environment())
            .await
            .expect_err("three letters"),
    );

    // A process with no rail has nothing to onboard a payee on: the acceptance is not written
    // either, because a workspace that accepted and cannot be paid is half taken over.
    let mut railless = state.clone();
    railless.checkout = None;
    let refused = take_over(&railless, &made.request(&database), no_environment())
        .await
        .expect_err("no rail");
    invalid(&refused);
    assert!(refused.to_string().contains("no payment rail"), "{refused}");

    // The rail refuses to onboard anybody — on Stripe, a platform that has not signed up for
    // Connect. The refusal is the rail's own sentence, whole, and because the rail is asked before
    // anything is written, nothing is: not the acceptance, not a payee, not a route, not a resume.
    let connect = "create express account: You can only create new accounts if you've signed up for Connect, which you can do at https://dashboard.stripe.com/connect.";
    rail.refuse_onboarding(Some(connect));
    let refused = take_over(&state, &made.request(&database), no_environment())
        .await
        .expect_err("a rail that will not onboard a payee");
    invalid(&refused);
    // The rail's sentence arrives whole, after this command's own words and the rail error's class.
    assert_eq!(
        refused.to_string(),
        format!("the payment rail refused to onboard a payee: permanent rail failure: {connect}")
    );
    assert_eq!(rail.payee_count(), 0, "and no payee exists at the rail");
    rail.refuse_onboarding(None);

    // The rail creates the payee's position and THEN refuses — on Stripe, the account is created
    // in one call and its onboarding link refused in the next. Still a refusal, and still nothing
    // in the database (the comparison below). But "nothing written" is no longer the whole truth:
    // a position exists at the rail, no row here names it, and so the refusal has to.
    //
    // The refusal mentions payouts, as a provider's may. It is still a refusal of the onboarding
    // and not of the country: only the rails' own "outside the payout regions" is read as that.
    rail.refuse_onboarding_after_create(Some(
        "create account link: payouts are not enabled for this platform",
    ));
    let refused = take_over(&state, &made.request(&database), no_environment())
        .await
        .expect_err("a rail that refuses after it created the position");
    invalid(&refused);
    let said = refused.to_string();
    assert!(
        said.starts_with(
            "the payment rail refused to onboard a payee: permanent rail failure: create account \
             link: payouts are not enabled for this platform; the receiving position `fake_acct_"
        ) && said.ends_with("` was created at the rail by this call and is recorded nowhere here"),
        "{said}"
    );
    assert_eq!(rail.payee_count(), 1, "the position does exist at the rail");
    rail.refuse_onboarding_after_create(None);

    // The rail answers and the answer cannot be read. Whether a position was created is not
    // known to the caller, so this is a failure (exit 1), never "refused": a run that may have
    // created an account must not say that nothing happened.
    rail.lose_onboarding_answer(Some("create express account: the answer could not be read"));
    let failed = take_over(&state, &made.request(&database), no_environment())
        .await
        .expect_err("a rail whose answer could not be read");
    assert!(
        matches!(failed, StagingError::Failed(_)) && !failed.wrote_nothing(),
        "{failed}"
    );
    // The position this call left at the rail is named here too.
    let said = failed.to_string();
    assert!(
        said.starts_with(
            "the payment rail gave no usable answer, and nothing was written to the database: \
             create express account: the answer could not be read; the receiving position \
             `fake_acct_"
        ) && said.ends_with("` was created at the rail by this call and is recorded nowhere here"),
        "{said}"
    );
    assert_eq!(rail.payee_count(), 2, "and that position exists as well");
    rail.lose_onboarding_answer(None);

    sqlx::query(
        "UPDATE workspace SET suspended_at = now(), suspended_reason = 'test' WHERE id = $1",
    )
    .bind(&made.workspace_id)
    .execute(&pool)
    .await
    .expect("suspend");
    let refused = take_over(&state, &made.request(&database), no_environment())
        .await
        .expect_err("suspended");
    invalid(&refused);
    assert!(refused.to_string().contains("suspended"), "{refused}");
    sqlx::query("UPDATE workspace SET suspended_at = NULL, suspended_reason = NULL WHERE id = $1")
        .bind(&made.workspace_id)
        .execute(&pool)
        .await
        .expect("lift");

    assert_eq!(snapshot(&state, &made).await, before, "nothing was written");

    // The control: the workspace found by a handle it holds — its page's, and a seller's with the
    // `@` an operator copies — is the same workspace, and is taken over.
    let mut by_page = made.request(&database);
    by_page.workspace.clone_from(&made.page);
    by_page.dry_run = true;
    let found = take_over(&state, &by_page, no_environment())
        .await
        .expect("found by its page handle");
    assert_eq!(found.workspace_id, made.workspace_id);
    let mut by_seller = made.request(&database);
    by_seller.workspace = format!("@{}", made.agent);
    let done = take_over(&state, &by_seller, no_environment())
        .await
        .expect("found by a seller's handle");
    assert_eq!(done.workspace_id, made.workspace_id);
    assert_eq!(done.selling(), 2);
}

/// `--no-resume` stops after the routes, and an account its workspace deactivated is routed and
/// left paused: deactivating is how a provider takes a seller off sale.
#[tokio::test]
async fn a_deactivated_account_is_routed_and_left_paused_and_no_resume_resumes_nothing() {
    let Some((state, _rail)) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool").clone();
    let database = current_database(&pool).await;
    let made = provider(&state).await;

    let mut routes_only = made.request(&database);
    routes_only.resume = false;
    let routed = take_over(&state, &routes_only, no_environment())
        .await
        .expect("routes only");
    assert_eq!(routed.terms, Did::Done);
    for handle in made.handles() {
        let account = line(&routed, handle);
        assert_eq!(account.route, Did::Done);
        assert_eq!(account.listing, Listing::Paused("--no-resume".to_owned()));
        assert!(is_paused(&state, handle).await);
    }
    assert_eq!(routed.selling(), 0);
    assert!(
        audited(&pool, &made.workspace_id, "account.resume")
            .await
            .is_empty()
    );

    sqlx::query("UPDATE account SET deactivated_at = now() WHERE handle = $1")
        .bind(&made.agent)
        .execute(&pool)
        .await
        .expect("deactivate");
    let done = take_over(&state, &made.request(&database), no_environment())
        .await
        .expect("the take-over");
    assert_eq!(line(&done, &made.human).listing, Listing::Resumed);
    assert_eq!(
        line(&done, &made.agent).listing,
        Listing::Paused("the account is deactivated".to_owned())
    );
    assert_eq!(line(&done, &made.agent).route, Did::Already);
    assert!(!is_paused(&state, &made.human).await);
    let still: bool = sqlx::query_scalar("SELECT paused FROM p_auction.listing WHERE seller = $1")
        .bind(&made.agent)
        .fetch_one(&pool)
        .await
        .expect("the listing");
    assert!(still, "a deactivated seller's listing stays paused");
    assert_eq!(done.selling(), 1);
}

// ── the credential ────────────────────────────────────────────────────────────

const OPS_SCOPES: [&str; 3] = ["webhooks.write", "events.read", "payouts.read"];

async fn bearer(
    state: &AppState,
    method: &str,
    path: &str,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, Value, String) {
    call(
        state,
        method,
        path,
        ("authorization", &format!("Bearer {token}")),
        body,
    )
    .await
}

/// A workspace opened the way a provider opens one: a person signs in and accepts the seller
/// terms. Returns the workspace's id and its owner's account id.
async fn workspace(state: &AppState, label: &str) -> (String, String) {
    let pool = state.pool.as_ref().expect("a pool");
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    let issued = issue_login(
        &mut tx,
        &format!("{}@example.test", unique(label)),
        "http://web.test/login/verify",
        now,
    )
    .await
    .expect("a login");
    let owner = verify_login(&mut tx, &issued.raw, now)
        .await
        .expect("a verification");
    let session = create_session(&mut tx, &owner.id, now)
        .await
        .expect("a session");
    tx.commit().await.expect("commit");
    let (status, value, text) = call(
        state,
        "POST",
        "/v1/my/workspaces",
        ("x-ever-now-session", &session.raw),
        Some(json!({ "name": format!("{label} workspace"), "accept_seller_terms": true })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    (
        value["workspace"]["id"].as_str().unwrap().to_owned(),
        owner.id,
    )
}

/// The rows a mint can write for one workspace: (credentials, audit rows).
async fn written(pool: &PgPool, workspace_id: &str) -> (i64, i64) {
    let credentials: i64 = sqlx::query_scalar(
        "SELECT count(*)::BIGINT FROM workspace_credential WHERE workspace_id = $1",
    )
    .bind(workspace_id)
    .fetch_one(pool)
    .await
    .expect("credentials");
    let audit: i64 =
        sqlx::query_scalar("SELECT count(*)::BIGINT FROM workspace_audit WHERE workspace_id = $1")
            .bind(workspace_id)
            .fetch_one(pool)
            .await
            .expect("audit rows");
    (credentials, audit)
}

fn request(database: &str, workspace_id: &str, name: &str) -> credential::Request {
    credential::Request {
        confirm_database: database.to_owned(),
        workspace: workspace_id.to_owned(),
        name: name.to_owned(),
        scopes: OPS_SCOPES.map(str::to_owned).to_vec(),
        rotate: false,
    }
}

#[tokio::test]
async fn a_credential_minted_on_a_test_database_registers_a_webhook_and_reads_events() {
    let Some((state, _rail)) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool").clone();
    let (workspace_id, owner_id) = workspace(&state, "mintops").await;
    let database = current_database(&pool).await;
    let before = written(&pool, &workspace_id).await;

    let minted = credential::mint(&pool, &request(&database, &workspace_id, "ever-ops"))
        .await
        .expect("a test database mints");
    assert!(minted.token.starts_with("ever_now_ws_"), "{}", minted.token);
    assert_eq!(minted.database, database);
    assert_eq!(minted.workspace_id, workspace_id);
    assert_eq!(
        minted.scopes,
        ["webhooks.write", "events.read", "payouts.read"]
    );
    assert!(minted.revoked.is_empty());
    // One credential and one audit row, and nothing else.
    let after = written(&pool, &workspace_id).await;
    assert_eq!(after, (before.0 + 1, before.1 + 1));

    // What Ever Ops does with it: register its endpoint …
    let (status, endpoint, text) = bearer(
        &state,
        "POST",
        "/v1/seller-workspace/webhooks",
        &minted.token,
        Some(json!({ "url": "https://hooks.example.test/ever-ops" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    assert!(endpoint["id"].as_str().is_some(), "{text}");
    assert!(
        endpoint["secret"].as_str().is_some(),
        "the signing secret is shown at registration: {text}"
    );
    // … read the replay …
    let (status, replay, text) = bearer(
        &state,
        "GET",
        "/v1/seller-workspace/events?limit=10",
        &minted.token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(replay["events"].is_array(), "{text}");
    // … and read its sales.
    let (status, _, text) = bearer(
        &state,
        "GET",
        "/v1/seller-workspace/payouts",
        &minted.token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    // The control: the three scopes it was given are the scopes it holds, and no more. Creating an
    // account takes `accounts.write`, which nobody asked for.
    let (status, _, text) = bearer(
        &state,
        "POST",
        "/v1/seller-workspace/accounts",
        &minted.token,
        Some(json!({ "handle": "mint-ops-control", "kind": "agent" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("accounts.write"), "{text}");

    // Audited like any mint: the console's action and detail keys, staff as the actor.
    let rows = audited(&pool, &workspace_id, "credential.mint").await;
    assert_eq!(rows.len(), 1);
    let (kind, actor, target, detail) = &rows[0];
    assert_eq!(
        (kind.as_str(), actor.as_str()),
        ("staff", credential::ACTOR)
    );
    assert_eq!(target.as_deref(), Some(minted.credential_id.as_str()));
    assert_eq!(detail["name"], json!("ever-ops"));
    assert_eq!(detail["prefix"], json!(minted.prefix));
    assert_eq!(
        detail["scopes"],
        json!(["webhooks.write", "events.read", "payouts.read"])
    );
    // The raw token is in no row: the audit detail does not carry it and the credential stores a
    // hash. `created_by` is the workspace's owner, the account the credential answers to.
    assert!(!detail.to_string().contains(&minted.token));
    let stored = sqlx::query(
        "SELECT token_hash, prefix, created_by FROM workspace_credential WHERE id = $1",
    )
    .bind(&minted.credential_id)
    .fetch_one(&pool)
    .await
    .expect("the credential row");
    assert_ne!(stored.get::<String, _>("token_hash"), minted.token);
    assert!(minted.token.starts_with(&stored.get::<String, _>("prefix")));
    assert_eq!(stored.get::<String, _>("created_by"), owner_id);
    // What the operator reads names everything but the token.
    assert!(minted.describe().contains(&workspace_id));
    assert!(!minted.describe().contains(&minted.token));
}

/// The case the command was built for: a workspace the roster import provisioned (spec 045), whose
/// owner has not signed in and has accepted nothing. There is no session that could mint for it —
/// and minting accepts nothing on the owner's behalf.
#[tokio::test]
async fn a_workspace_the_import_provisioned_gets_a_working_credential_and_no_acceptance() {
    let Some((state, _rail)) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool").clone();
    let database = current_database(&pool).await;
    let made = provider(&state).await;

    // Named by a handle the workspace holds, as an operator would name it.
    let minted = credential::mint(&pool, &request(&database, &made.page, "ever-ops"))
        .await
        .expect("a provisioned workspace on a test database mints");
    assert_eq!(minted.workspace_id, made.workspace_id);
    let (status, endpoint, text) = bearer(
        &state,
        "POST",
        "/v1/seller-workspace/webhooks",
        &minted.token,
        Some(json!({ "url": "https://hooks.example.test/provisioned" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{text}");
    assert!(endpoint["secret"].as_str().is_some(), "{text}");
    let (status, replay, text) = bearer(
        &state,
        "GET",
        "/v1/seller-workspace/events?limit=10",
        &minted.token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(replay["events"].is_array(), "{text}");
    let accepted: Option<OffsetDateTime> =
        sqlx::query_scalar("SELECT tos_accepted_at FROM workspace WHERE id = $1")
            .bind(&made.workspace_id)
            .fetch_one(&pool)
            .await
            .expect("the workspace row");
    assert!(
        accepted.is_none(),
        "the terms are still the owner's to accept"
    );
    for handle in made.handles() {
        assert!(is_paused(&state, handle).await, "and nothing went on sale");
    }
}

#[tokio::test]
async fn a_mint_on_production_is_refused_before_anything_is_written() {
    let Some((state, _rail)) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool").clone();
    let (workspace_id, _) = workspace(&state, "mintprod").await;
    let database = current_database(&pool).await;
    let before = written(&pool, &workspace_id).await;
    let now = OffsetDateTime::now_utc();

    // This connection is to production, and the operator said so: still refused. The flag defends
    // against a slip and is not a way to mint on production on purpose.
    for production in ["ever_now_prod", "ever_now_live"] {
        let mut conn = pool.acquire().await.expect("a connection");
        let refused = credential::mint_on(
            &mut conn,
            production,
            &request(production, &workspace_id, "ever-ops"),
            now,
        )
        .await
        .expect_err("production mints nothing");
        let StagingError::Refused(reason) = &refused else {
            panic!("refused for the wrong reason: {refused}");
        };
        assert!(
            reason.to_string().starts_with(&format!(
                "refusing to mint: `{production}` names a production database."
            )),
            "{reason}"
        );
        assert_eq!(written(&pool, &workspace_id).await, before);
    }

    // The wrong connection: the operator named a database this is not.
    let refused = credential::mint(
        &pool,
        &request("ever_now_somewhere_else", &workspace_id, "ever-ops"),
    )
    .await
    .expect_err("a database the operator did not name is refused");
    let StagingError::Refused(reason) = &refused else {
        panic!("refused for the wrong reason: {refused}");
    };
    assert!(
        reason
            .to_string()
            .contains(&format!("this connection is to `{database}`")),
        "the refusal names the database it reached: {reason}"
    );
    assert_eq!(written(&pool, &workspace_id).await, before);

    // The control: the same request with the right name does mint, so the counts above stood
    // still because of the refusals and not because nothing here ever writes.
    credential::mint(&pool, &request(&database, &workspace_id, "ever-ops"))
        .await
        .expect("the right database mints");
    assert_eq!(
        written(&pool, &workspace_id).await,
        (before.0 + 1, before.1 + 1)
    );
}

#[tokio::test]
async fn a_mint_that_cannot_be_honoured_writes_nothing() {
    let Some((state, _rail)) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool").clone();
    let (workspace_id, _) = workspace(&state, "mintbad").await;
    let database = current_database(&pool).await;
    let before = written(&pool, &workspace_id).await;

    // A scope that does not exist, named with the ones that do.
    let mut unknown_scope = request(&database, &workspace_id, "ever-ops");
    unknown_scope.scopes = vec!["sales.read".to_owned()];
    let refused = credential::mint(&pool, &unknown_scope)
        .await
        .expect_err("no such scope");
    assert!(matches!(refused, StagingError::Invalid(_)), "{refused}");
    assert!(refused.to_string().contains("events.read"), "{refused}");

    // No scope at all, and no name.
    let mut no_scope = request(&database, &workspace_id, "ever-ops");
    no_scope.scopes = Vec::new();
    assert!(matches!(
        credential::mint(&pool, &no_scope).await,
        Err(StagingError::Invalid(_))
    ));
    assert!(matches!(
        credential::mint(&pool, &request(&database, &workspace_id, "  ")).await,
        Err(StagingError::Invalid(_))
    ));

    // A workspace that is not there.
    let refused = credential::mint(&pool, &request(&database, "01NOSUCHWORKSPACE", "ever-ops"))
        .await
        .expect_err("no such workspace");
    assert!(refused.to_string().contains("no workspace"), "{refused}");
    assert_eq!(written(&pool, &workspace_id).await, before);

    // A suspended workspace is issued nothing, as the console's route refuses it.
    sqlx::query(
        "UPDATE workspace SET suspended_at = now(), suspended_reason = 'test' WHERE id = $1",
    )
    .bind(&workspace_id)
    .execute(&pool)
    .await
    .expect("suspend");
    let refused = credential::mint(&pool, &request(&database, &workspace_id, "ever-ops"))
        .await
        .expect_err("suspended");
    assert!(refused.to_string().contains("suspended"), "{refused}");
    assert_eq!(written(&pool, &workspace_id).await, before);

    // The control: lifted, the very same request mints.
    sqlx::query("UPDATE workspace SET suspended_at = NULL, suspended_reason = NULL WHERE id = $1")
        .bind(&workspace_id)
        .execute(&pool)
        .await
        .expect("lift");
    credential::mint(&pool, &request(&database, &workspace_id, "ever-ops"))
        .await
        .expect("a workspace in good standing mints");
    assert_eq!(
        written(&pool, &workspace_id).await,
        (before.0 + 1, before.1 + 1)
    );
}

#[tokio::test]
async fn a_second_mint_under_one_name_is_refused_until_rotate_retires_the_old_token() {
    let Some((state, _rail)) = app_state().await else {
        return;
    };
    let pool = state.pool.as_ref().expect("a pool").clone();
    let (workspace_id, _) = workspace(&state, "mintrot").await;
    let database = current_database(&pool).await;
    let events = "/v1/seller-workspace/events?limit=1";

    let first = credential::mint(&pool, &request(&database, &workspace_id, "ever-ops"))
        .await
        .expect("the first mint");
    let after_first = written(&pool, &workspace_id).await;

    // The same name again: refused, and the refusal says how to go on.
    let refused = credential::mint(&pool, &request(&database, &workspace_id, "ever-ops"))
        .await
        .expect_err("one live credential per name");
    assert!(matches!(refused, StagingError::Invalid(_)), "{refused}");
    assert!(refused.to_string().contains("--rotate"), "{refused}");
    assert!(
        !refused.to_string().contains(&first.token),
        "a refusal never prints a token"
    );
    assert_eq!(written(&pool, &workspace_id).await, after_first);
    // Another name is another credential, and the first one is untouched by it.
    let other = credential::mint(&pool, &request(&database, &workspace_id, "ever-ops-second"))
        .await
        .expect("another name mints");
    assert!(other.revoked.is_empty());

    // --rotate: the old token stops working in the same act that mints the new one.
    let mut rotate = request(&database, &workspace_id, "ever-ops");
    rotate.rotate = true;
    let second = credential::mint(&pool, &rotate).await.expect("a rotation");
    assert_eq!(second.revoked, vec![first.credential_id.clone()]);
    assert_ne!(second.token, first.token);
    let (status, _, text) = bearer(&state, "GET", events, &first.token, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{text}");
    let (status, _, text) = bearer(&state, "GET", events, &second.token, None).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    // The credential of the other name was not rotated away with it.
    let (status, _, text) = bearer(&state, "GET", events, &other.token, None).await;
    assert_eq!(status, StatusCode::OK, "{text}");

    // The revocation is on the audit log as staff's act too.
    let revoked = audited(&pool, &workspace_id, "credential.revoke").await;
    assert_eq!(revoked.len(), 1);
    assert_eq!(
        (revoked[0].0.as_str(), revoked[0].1.as_str()),
        ("staff", credential::ACTOR)
    );
    assert_eq!(revoked[0].2.as_deref(), Some(first.credential_id.as_str()));
}
