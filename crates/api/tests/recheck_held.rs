// SPDX-License-Identifier: Apache-2.0
//! Text held because the screen could not answer is asked about again, once it can (D85 §3).
//!
//! Every test files its text through the real routes during an outage, then asks again through the
//! function the API's own loop calls. Requires real Postgres, as the gate's tests do.

#![allow(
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
use ever_now_api::recheck::{ACTOR, Rechecked, recheck};
use ever_now_api::{AppState, plugins, router};
use ever_now_db::{PgPool, apply as apply_migrations, connect};
use ever_now_moderation_api::{Category, FailureClass, Surface, Verdict, fake::FixedScreen};
use ever_now_plugin_moderation_ai::store::{self, NewSubmission, ScreenMeta, UnjudgedHold};
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use sqlx::{Acquire as _, PgConnection, Row as _};
use time::{Duration, OffsetDateTime};
use tower::ServiceExt as _;

const OUTAGE: Verdict = Verdict::Unavailable {
    class: FailureClass::RateLimited,
};

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either"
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

fn answering(pool: &PgPool, verdict: Verdict) -> AppState {
    AppState::new(Hub::new())
        .with_pool(pool.clone())
        .with_screen(
            Some(Arc::new(FixedScreen::new(verdict))),
            Some("test-policy".to_owned()),
        )
}

/// A claimable name no other test holds: the clock keeps it fresh across runs, the counter within
/// one.
fn unique(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = OffsetDateTime::now_utc().unix_timestamp_nanos();
    let short = u64::try_from(nanos).unwrap_or(u64::MAX) & 0xffff_ffff_ffff;
    let seq = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{label}{short:012x}{seq}")
}

/// An account and its session, without a handle.
async fn account(conn: &mut PgConnection, label: &str) -> (String, String) {
    let now = OffsetDateTime::now_utc();
    let mut tx = conn.begin().await.expect("begin");
    let issued = ever_now_auth::issue_login(
        &mut tx,
        &format!("{}@example.test", unique(label)),
        "http://admin.test/login/verify",
        now,
    )
    .await
    .expect("issue");
    let account = ever_now_auth::verify_login(&mut tx, &issued.raw, now)
        .await
        .expect("verify");
    let session = ever_now_auth::create_session(&mut tx, &account.id, now)
        .await
        .expect("session");
    tx.commit().await.expect("commit");
    (account.id, session.raw)
}

/// A seller with a claimed handle, and their session.
async fn seller(conn: &mut PgConnection, label: &str) -> (String, String) {
    let (id, token) = account(conn, label).await;
    let handle = unique(label);
    let mut tx = conn.begin().await.expect("begin");
    ever_now_auth::claim_handle(&mut tx, &id, &handle)
        .await
        .expect("claim");
    tx.commit().await.expect("commit");
    (handle, token)
}

async fn send(
    state: &AppState,
    method: &str,
    uri: &str,
    token: &str,
    body: &Value,
) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("a request");
    answer(state, request).await
}

async fn answer(state: &AppState, request: Request<Body>) -> (StatusCode, Value) {
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("the router answers");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("a body");
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

async fn save_bio(state: &AppState, token: &str, bio: &str) {
    let (status, body) = send(
        state,
        "PUT",
        "/v1/my/profile",
        token,
        &json!({ "bio": bio }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

async fn public_bio(state: &AppState, handle: &str) -> Value {
    let request = Request::builder()
        .uri(format!("/v1/profiles/{handle}"))
        .body(Body::empty())
        .expect("a request");
    answer(state, request).await.1["bio"].clone()
}

/// The held version about `subject`, and whether the loop would be offered it.
async fn held(
    conn: &mut PgConnection,
    surface: &str,
    subject: &str,
) -> (String, Option<UnjudgedHold>) {
    let id: String = sqlx::query_scalar(
        "SELECT id FROM p_moderation.submission
          WHERE surface = $1 AND subject_id = $2 AND state = 'held'",
    )
    .bind(surface)
    .bind(subject)
    .fetch_one(&mut *conn)
    .await
    .expect("a held submission");
    let offered = offered(conn, &id).await;
    (id, offered)
}

/// The queue is shared with every test in the database, so it is entered just before this one: an
/// id's own start sorts below it and above everything older.
async fn offered(conn: &mut PgConnection, id: &str) -> Option<UnjudgedHold> {
    store::next_unjudged(conn, &id[..id.len() - 1])
        .await
        .expect("the queue")
        .filter(|hold| hold.submission_id == id)
}

/// The two records of a submission: what the screen said, and where the review stands.
#[derive(Debug, PartialEq, Eq)]
struct Record {
    state: String,
    verdict: String,
    categories: Vec<String>,
    failure_class: Option<String>,
    priority: i16,
    due_at: OffsetDateTime,
    review: String,
    decided_by: Option<String>,
    events: i64,
}

async fn record(conn: &mut PgConnection, id: &str) -> Record {
    let row = sqlx::query(
        "SELECT s.state, c.verdict, c.categories, c.failure_class, r.priority, r.due_at,
                r.state AS review, r.decided_by,
                (SELECT count(*) FROM ever_now_outbox o
                  WHERE o.data->>'submission_id' = s.id) AS events
           FROM p_moderation.submission s
           JOIN p_moderation.screen c ON c.submission_id = s.id
           JOIN p_moderation.review r ON r.submission_id = s.id
          WHERE s.id = $1",
    )
    .bind(id)
    .fetch_one(&mut *conn)
    .await
    .expect("the records");
    Record {
        state: row.get("state"),
        verdict: row.get("verdict"),
        categories: row.get("categories"),
        failure_class: row.get("failure_class"),
        priority: row.get("priority"),
        due_at: row.get("due_at"),
        review: row.get("review"),
        decided_by: row.get("decided_by"),
        events: row.get("events"),
    }
}

/// The bio a seller saved during an outage goes live by itself once the screen passes it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bio_held_by_an_outage_goes_live_once_the_screen_passes_it() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let (handle, token) = seller(&mut conn, "rcpass").await;
    let down = answering(&pool, OUTAGE);
    save_bio(&down, &token, "I repair bicycles in Lisbon.").await;
    let (id, offered_now) = held(&mut conn, "profile.bio", &handle).await;
    assert!(public_bio(&down, &handle).await.is_null());

    let back = answering(&pool, Verdict::Pass);
    let outcome = recheck(&back, &offered_now.expect("an unjudged hold is offered"))
        .await
        .expect("the re-check");

    assert_eq!(outcome, Rechecked::Cleared { published: true });
    assert_eq!(
        public_bio(&back, &handle).await,
        "I repair bicycles in Lisbon."
    );
    let record = record(&mut conn, &id).await;
    assert_eq!(record.state, "published", "a pass, like any other");
    assert_eq!(record.verdict, "pass");
    assert_eq!(record.failure_class, None);
    assert_eq!(record.review, "approved");
    assert_eq!(record.decided_by.as_deref(), Some(ACTOR));
    assert!(offered(&mut conn, &id).await.is_none());
}

/// What does not pass stays with a person, who now sees why, and whose deadline is the tier's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_text_that_does_not_pass_stays_held_under_the_verdict_it_got() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    for (label, verdict, stored, tier) in [
        (
            "rcfail",
            Verdict::Fail {
                categories: vec![Category::SexualServices],
            },
            "fail",
            0,
        ),
        (
            "rcunsure",
            Verdict::Unsure {
                categories: vec![Category::UnlicensedRegulated],
            },
            "unsure",
            1,
        ),
    ] {
        let (handle, token) = seller(&mut conn, label).await;
        save_bio(&answering(&pool, OUTAGE), &token, "Something to judge.").await;
        let (id, hold) = held(&mut conn, "profile.bio", &handle).await;
        let before = record(&mut conn, &id).await;

        let back = answering(&pool, verdict.clone());
        let outcome = recheck(&back, &hold.expect("offered"))
            .await
            .expect("asked");

        assert_eq!(outcome, Rechecked::HeldForAPerson);
        assert!(public_bio(&back, &handle).await.is_null(), "{stored}");
        let after = record(&mut conn, &id).await;
        assert_eq!(after.state, "held");
        assert_eq!(after.review, "open");
        assert_eq!(after.verdict, stored);
        assert_eq!(after.categories.len(), 1, "{stored}");
        assert_eq!(after.failure_class, None);
        assert_eq!(after.priority, tier, "{stored}");
        assert!(after.due_at <= before.due_at, "never a later deadline");
        if tier == 0 {
            let latest = OffsetDateTime::now_utc() + Duration::hours(24);
            assert!(after.due_at <= latest, "the hard tier has 24 hours");
        }
        assert_eq!(after.events, before.events + 1, "the hold is announced");
        assert!(
            offered(&mut conn, &id).await.is_none(),
            "a judged text is never asked about again"
        );
    }
}

/// While the screen still cannot answer, nothing moves and nobody is alerted twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_outage_that_goes_on_changes_nothing() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let (handle, token) = seller(&mut conn, "rcstill").await;
    let down = answering(&pool, OUTAGE);
    save_bio(&down, &token, "Still waiting.").await;
    let (id, hold) = held(&mut conn, "profile.bio", &handle).await;
    let before = record(&mut conn, &id).await;

    let outcome = recheck(&down, &hold.expect("offered"))
        .await
        .expect("asked");

    assert_eq!(outcome, Rechecked::StillNoAnswer(FailureClass::RateLimited));
    assert_eq!(record(&mut conn, &id).await, before);
    assert!(offered(&mut conn, &id).await.is_some(), "asked again later");
}

/// Bytes a model once failed are not offered, even when their newest filing met an outage.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_text_the_screen_once_failed_is_left_to_a_person() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let (handle, token) = seller(&mut conn, "rconce").await;
    let fail = Verdict::Fail {
        categories: vec![Category::FraudOrSpam],
    };
    save_bio(&answering(&pool, fail), &token, "Judged once.").await;
    save_bio(&answering(&pool, OUTAGE), &token, "Another text.").await;
    let (_, another) = held(&mut conn, "profile.bio", &handle).await;
    assert!(another.is_some(), "the control: other bytes are offered");

    save_bio(&answering(&pool, OUTAGE), &token, "Judged once.").await;

    let (id, hold) = held(&mut conn, "profile.bio", &handle).await;
    assert_eq!(record(&mut conn, &id).await.verdict, "unavailable");
    assert!(hold.is_none(), "these bytes were judged already");
}

/// A seller who replaces the text while the screen is being asked about it is not overruled.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_text_replaced_meanwhile_is_not_published() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let (handle, token) = seller(&mut conn, "rcrace").await;
    let down = answering(&pool, OUTAGE);
    save_bio(&down, &token, "The first version.").await;
    let (_, first) = held(&mut conn, "profile.bio", &handle).await;
    save_bio(&down, &token, "The second version.").await;

    let back = answering(&pool, Verdict::Pass);
    let outcome = recheck(&back, &first.expect("offered"))
        .await
        .expect("asked");

    assert_eq!(outcome, Rechecked::Overtaken);
    assert!(public_bio(&back, &handle).await.is_null());
    let (_, second) = held(&mut conn, "profile.bio", &handle).await;
    assert!(second.is_some(), "the newer version waits its own turn");
}

/// Two API processes ask about one text at once: the first answer stands.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_first_of_two_answers_stands() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let (handle, token) = seller(&mut conn, "rctwo").await;
    save_bio(&answering(&pool, OUTAGE), &token, "Asked twice.").await;
    let (id, hold) = held(&mut conn, "profile.bio", &handle).await;
    let hold = hold.expect("offered");
    let fail = Verdict::Fail {
        categories: vec![Category::IllegalServices],
    };

    let first = recheck(&answering(&pool, fail), &hold)
        .await
        .expect("asked");
    let second = recheck(&answering(&pool, Verdict::Pass), &hold)
        .await
        .expect("asked");

    assert_eq!(first, Rechecked::HeldForAPerson);
    assert_eq!(second, Rechecked::Overtaken, "a pass does not undo a fail");
    assert_eq!(record(&mut conn, &id).await.verdict, "fail");
    let state = answering(&pool, Verdict::Pass);
    assert!(public_bio(&state, &handle).await.is_null());
}

/// A cleared handle is not claimed for its owner, and claiming it needs no second answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cleared_handle_can_be_claimed_even_if_the_screen_is_down_again() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let (id, token) = account(&mut conn, "rchandle").await;
    let wanted = unique("rcwanted");
    let claim = json!({ "handle": wanted });
    let down = answering(&pool, OUTAGE);
    let (status, body) = send(&down, "POST", "/v1/handles/claim", &token, &claim).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let (submission, hold) = {
        let id: String = sqlx::query_scalar(
            "SELECT id FROM p_moderation.submission WHERE content = $1 AND state = 'held'",
        )
        .bind(&wanted)
        .fetch_one(&mut *conn)
        .await
        .expect("the held handle");
        let hold = offered(&mut conn, &id).await;
        (id, hold)
    };

    let outcome = recheck(&answering(&pool, Verdict::Pass), &hold.expect("offered"))
        .await
        .expect("asked");

    assert_eq!(outcome, Rechecked::Cleared { published: false });
    assert_eq!(record(&mut conn, &submission).await.state, "approved");
    let claimed: Option<String> = sqlx::query_scalar("SELECT handle FROM account WHERE id = $1")
        .bind(&id)
        .fetch_one(&mut *conn)
        .await
        .expect("the account");
    assert!(claimed.is_none(), "clearing a handle claims nothing");

    let (status, body) = send(&down, "POST", "/v1/handles/claim", &token, &claim).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// The queue goes round: one text the screen cannot read does not stand in front of the next.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_waiting_text_gets_its_turn() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let down = answering(&pool, OUTAGE);
    let mut ids = Vec::new();
    for text in ["The first to wait.", "The second to wait."] {
        let (handle, token) = seller(&mut conn, "rcturn").await;
        save_bio(&down, &token, text).await;
        ids.push(held(&mut conn, "profile.bio", &handle).await.0);
    }

    let after_first = store::next_unjudged(&mut conn, &ids[0])
        .await
        .expect("the queue")
        .expect("a hold");
    assert!(after_first.submission_id > ids[0], "it moves on");
    assert!(after_first.submission_id <= ids[1]);

    let past_the_end = store::next_unjudged(&mut conn, "ZZZZZZZZZZZZZZZZZZZZZZZZZZ")
        .await
        .expect("the queue")
        .expect("a hold");
    assert!(past_the_end.submission_id <= ids[0], "and starts again");
}

/// Files a text straight into the store, held by an outage.
async fn filed(conn: &mut PgConnection, submission: &NewSubmission) -> String {
    let meta = ScreenMeta {
        model: "test-model".to_owned(),
        provider: None,
        policy_version: "test-policy".to_owned(),
        latency_ms: None,
    };
    store::record(conn, submission, &OUTAGE, &meta, OffsetDateTime::now_utc())
        .await
        .expect("a filed text")
        .submission_id
}

/// A person who refuses a label refuses it on the seller's other link too: the screen is not asked
/// about that one, and an answer on its way when they refused publishes nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_text_a_person_refused_elsewhere_is_not_published() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let owner = unique("rctwin");
    let label = |link: String| {
        NewSubmission::new(Surface::ExternalLink, "link.label", link, "The same words.")
            .owned_by(&owner)
    };
    let one = filed(&mut conn, &label(unique("link"))).await;
    let two = filed(&mut conn, &label(unique("link"))).await;
    let asked = offered(&mut conn, &two).await.expect("offered so far");

    let no = Some("Not on a public page.");
    store::settle(
        &mut conn,
        &one,
        false,
        "staff",
        no,
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("a refusal");

    assert!(offered(&mut conn, &two).await.is_none());
    let outcome = recheck(&answering(&pool, Verdict::Pass), &asked)
        .await
        .expect("asked");
    assert_eq!(outcome, Rechecked::Overtaken);
    let record = record(&mut conn, &two).await;
    assert_eq!(
        (record.state.as_str(), record.verdict.as_str()),
        ("held", "unavailable")
    );
}

/// Going back to words a person approved withdraws the newer ones still waiting: they are not put in
/// their place later.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn going_back_to_approved_words_withdraws_the_ones_waiting() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let (handle, token) = seller(&mut conn, "rcback").await;
    let down = answering(&pool, OUTAGE);
    let up = answering(&pool, Verdict::Pass);
    for verdict in [true, false] {
        let (first, newer) = (
            format!("Decided by a person: {verdict}."),
            format!("Written in the outage: {verdict}."),
        );
        save_bio(&down, &token, &first).await;
        let (id, _) = held(&mut conn, "profile.bio", &handle).await;
        let why = Some("Say what you do.");
        store::settle(
            &mut conn,
            &id,
            verdict,
            "staff",
            why,
            OffsetDateTime::now_utc(),
        )
        .await
        .expect("a decision");
        save_bio(&up, &token, "What is live.").await;
        save_bio(&down, &token, &newer).await;
        let (waiting, hold) = held(&mut conn, "profile.bio", &handle).await;

        save_bio(&down, &token, &first).await;

        assert_eq!(record(&mut conn, &waiting).await.state, "superseded");
        let outcome = recheck(&up, &hold.expect("offered")).await.expect("asked");
        assert_eq!(outcome, Rechecked::Overtaken);
        let live = if verdict {
            first.as_str()
        } else {
            "What is live."
        };
        assert_eq!(public_bio(&up, &handle).await, live);
    }
}

/// A text that passes and has nowhere to go is a person's to close. It is not asked about for ever.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_text_that_cannot_be_published_is_asked_about_once() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let gone = unique("rcgone");
    let name = NewSubmission::new(
        Surface::ProfileDisplayName,
        "provider.page_name",
        &gone,
        "A page that is gone",
    )
    .owned_by(&gone);
    let id = filed(&mut conn, &name).await;
    let hold = offered(&mut conn, &id).await.expect("offered");

    let outcome = recheck(&answering(&pool, Verdict::Pass), &hold)
        .await
        .expect("asked");

    assert_eq!(outcome, Rechecked::HeldForAPerson);
    let record = record(&mut conn, &id).await;
    assert_eq!(
        (record.state.as_str(), record.verdict.as_str()),
        ("held", "pass")
    );
    assert_eq!(record.review, "open");
    assert!(offered(&mut conn, &id).await.is_none());
}
