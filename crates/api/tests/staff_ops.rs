// SPDX-License-Identifier: Apache-2.0
//! The rest of the staff desk over HTTP: appeals, the ledger read, suspension, the payout tier.
//!
//! Same discipline as `staff_gate.rs`, and for the same reason: **every refusal is paired with the
//! same request succeeding under the condition that is supposed to admit it**, and every assertion
//! that something is ABSENT is paired with a control that proves the assertion can see it when it
//! is present (constitution 2.1). A suite that only ever checks for absence passes just as well
//! against a route that returns nothing at all.
//!
//! The two absences that carry the most weight here:
//!
//! - **An appeal ruling writes no ledger entry** (D76 §3, D97 §2). The control posts a real entry
//!   through `ever_now_ledger::post` and shows the same counter move, so "the count did not change"
//!   is a measurement rather than a query that never worked.
//! - **The queue is empty because nothing can file** (D76 not in force). The control files one
//!   through the store and shows it appear, so an empty list is not a broken read.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use ever_now_api::{AppState, plugins, router};
use ever_now_auth::{
    Account, Scope, SeedKey,
    scopes::grant_scope,
    staff::{begin_enrolment, confirm_enrolment, create_admin_session, mark_session_verified},
    totp,
};
use ever_now_core::{Currency, Money, PlatformEntity};
use ever_now_db::{PgPool, apply as apply_migrations, connect};
use ever_now_plugin_moderation_ai::appeal;
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use sqlx::{Acquire as _, PgConnection, Row as _};
use time::OffsetDateTime;
use tower::ServiceExt as _;

// ── Harness ────────────────────────────────────────────────────────────────────────────────────

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the staff desk is a \
             security path and a silent skip would make a green run meaningless"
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

fn key() -> SeedKey {
    use base64::Engine as _;
    SeedKey::from_base64(&base64::engine::general_purpose::STANDARD.encode([41_u8; 32]))
        .expect("a 32-byte key")
}

async fn staff_state() -> Option<(AppState, PgPool)> {
    let pool = pool().await?;
    let state = AppState::new(Hub::new())
        .with_pool(pool.clone())
        .with_totp_key(Some(key()));
    Some((state, pool))
}

fn nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default()
}

fn unique_email(label: &str) -> String {
    format!("{label}-{}@example.test", nanos())
}

async fn fresh_account(conn: &mut PgConnection, label: &str) -> Account {
    let now = OffsetDateTime::now_utc();
    let mut tx = conn.begin().await.expect("begin");
    let issued = ever_now_auth::issue_login(
        &mut tx,
        &unique_email(label),
        "http://admin.test/login/verify",
        now,
    )
    .await
    .expect("issue");
    let account = ever_now_auth::verify_login(&mut tx, &issued.raw, now)
        .await
        .expect("verify");
    tx.commit().await.expect("commit");
    account
}

async fn grant(conn: &mut PgConnection, account: &Account, scope: Scope, granter: &Account) {
    let mut tx = conn.begin().await.expect("begin");
    grant_scope(
        &mut tx,
        &account.id,
        scope,
        &granter.id,
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("grant");
    tx.commit().await.expect("commit");
}

async fn admin_session(conn: &mut PgConnection, account: &Account) -> String {
    let mut tx = conn.begin().await.expect("begin");
    let session = create_admin_session(&mut tx, &account.id, OffsetDateTime::now_utc())
        .await
        .expect("session");
    tx.commit().await.expect("commit");
    session.raw
}

async fn enrol_and_present(conn: &mut PgConnection, account: &Account, token: &str) {
    let seed_key = key();
    let now = OffsetDateTime::now_utc();
    let mut tx = conn.begin().await.expect("begin");
    begin_enrolment(&mut tx, &seed_key, account, "Ever Now test", false, now)
        .await
        .expect("enrol");
    tx.commit().await.expect("commit");

    let row =
        sqlx::query("SELECT secret_cipher, secret_nonce FROM account_totp WHERE account_id = $1")
            .bind(&account.id)
            .fetch_one(&mut *conn)
            .await
            .expect("a stored factor");
    let cipher: Vec<u8> = row.try_get("secret_cipher").expect("cipher");
    let nonce: Vec<u8> = row.try_get("secret_nonce").expect("nonce");
    let seed = seed_key.open(&account.id, &cipher, &nonce).expect("open");
    let code = totp::code_at(
        &seed,
        totp::step_at(u64::try_from(now.unix_timestamp()).unwrap()),
    );

    let mut tx = conn.begin().await.expect("begin");
    confirm_enrolment(&mut tx, &seed_key, &account.id, &code, true, now)
        .await
        .expect("confirm");
    mark_session_verified(&mut tx, token, now)
        .await
        .expect("mark");
    tx.commit().await.expect("commit");
}

/// A holder ready to act: grants held, factor enrolled, factor presented on this session.
async fn ready_holder(
    conn: &mut PgConnection,
    label: &str,
    scopes: &[Scope],
    granter: &Account,
) -> (Account, String) {
    let account = fresh_account(conn, label).await;
    for scope in scopes {
        grant(conn, &account, *scope, granter).await;
    }
    let token = admin_session(conn, &account).await;
    enrol_and_present(conn, &account, &token).await;
    (account, token)
}

fn request(
    method: &str,
    path: &str,
    token: Option<&str>,
    payload: Option<&Value>,
) -> Request<Body> {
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

fn parse(body: &str) -> Value {
    serde_json::from_str(body).expect("a JSON body")
}

/// Files an appeal directly through the store — the writer the escrow lane will call when D76
/// lands. No route does this, which is exactly why the queue is empty in production.
async fn file_appeal(conn: &mut PgConnection, seller: &str, links: &[&str]) -> String {
    let now = OffsetDateTime::now_utc();
    let mut tx = conn.begin().await.expect("begin");
    let id = appeal::file(
        &mut tx,
        &appeal::NewAppeal {
            slot_id: format!("slot-{}", nanos()),
            seller_handle: seller.to_owned(),
            buyer_account_id: format!("buyer-{}", nanos()),
            refusal_reason: "the call never happened".to_owned(),
            seller_statement: "I was in the call for the full hour.".to_owned(),
            evidence: links
                .iter()
                .map(|url| appeal::Evidence {
                    url_as_submitted: (*url).to_owned(),
                    submitted_at: now,
                })
                .collect(),
        },
        now,
    )
    .await
    .expect("file");
    tx.commit().await.expect("commit");
    id
}

/// Serialises the global ledger measurement against the sibling test that writes to it.
///
/// [`ledger_entry_count`] counts EVERY row in `ledger_entry`, deliberately: "the ruling wrote no
/// entry" is a claim about the ledger, not about the rows one test recognises, and a scoped count
/// would let a genuinely stray write past. Correct — and, for the same reason, not isolated:
/// `the_ledger_read_is_gated_by_its_own_scope` posts a real entry through `ever_now_ledger::post`,
/// and `cargo test` runs it in parallel with `ruling_an_appeal_records_the_outcome_and_moves_no_money`
/// in this same binary. When that post lands between the two counts, the appeal test fails saying
/// the ruling wrote a ledger entry — which is a lie about the product, produced by the harness.
///
/// Measured on this tree, same database, same binary: 1 failure in 12 parallel runs of just those
/// two tests (`left: 18, right: 19`), and 0 in 12 with `--test-threads=1`. The lock keeps the
/// strong global measurement and removes the race, rather than weakening the assertion to hide it.
static LEDGER_MEASUREMENT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn ledger_entry_count(conn: &mut PgConnection) -> i64 {
    sqlx::query("SELECT count(*) AS n FROM ledger_entry")
        .fetch_one(&mut *conn)
        .await
        .expect("count")
        .try_get("n")
        .expect("n")
}

/// The control for every "no money moved" assertion: post a real entry and watch the counter move.
async fn post_one_ledger_entry(conn: &mut PgConnection) {
    let suffix = nanos();
    let gateway = format!("gateway:staff-ops:{suffix}");
    let seller = format!("seller:staff-ops:{suffix}");
    let mut tx = conn.begin().await.expect("begin");
    ever_now_ledger::ensure_account(&mut tx, &gateway, "asset", "USD")
        .await
        .expect("account");
    ever_now_ledger::ensure_account(&mut tx, &seller, "liability", "USD")
        .await
        .expect("account");
    ever_now_ledger::post(
        &mut tx,
        &ever_now_ledger::NewEntry::new(
            "bid.captured",
            PlatformEntity::new("ever-technologies-ltd").unwrap(),
            vec![
                ever_now_ledger::Posting::debit(&gateway, Money::from_minor(1_000, Currency::Usd)),
                ever_now_ledger::Posting::credit(&seller, Money::from_minor(1_000, Currency::Usd))
                    .unwrap(),
            ],
        )
        .with_reference(format!("staff-ops-control:{suffix}")),
    )
    .await
    .expect("post");
    tx.commit().await.expect("commit");
}

// ── Appeals ────────────────────────────────────────────────────────────────────────────────────

/// The empty queue says WHY it is empty, and the control proves the read is not simply broken.
#[tokio::test]
async fn the_appeals_queue_is_empty_because_nothing_can_file_yet() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let owner = fresh_account(&mut conn, "ops-owner").await;
    let (_holder, token) =
        ready_holder(&mut conn, "appeal-empty", &[Scope::AppealRule], &owner).await;

    let (status, body) = send(
        &state,
        request("GET", "/v1/staff/appeals?limit=200", Some(&token), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let payload = parse(&body);
    assert!(
        payload["why_empty"]
            .as_str()
            .expect("a why_empty line")
            .contains("D76"),
        "an empty queue must say the escrow refusal path is not in force, not 'no results': {body}"
    );
    assert!(
        payload["notice"]
            .as_str()
            .expect("the standing notice")
            .contains("moves money"),
        "every appeal surface carries the no-money banner: {body}"
    );

    // THE CONTROL. Without it, "the list is empty" would pass just as well against a read that
    // never returns anything.
    let handle = format!("seller-{}", nanos());
    let filed = file_appeal(&mut conn, &handle, &["https://example.test/recording"]).await;
    let (status, body) = send(
        &state,
        request("GET", "/v1/staff/appeals?limit=200", Some(&token), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let payload = parse(&body);
    let ids: Vec<&str> = payload["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["id"].as_str().expect("an id"))
        .collect();
    assert!(
        ids.contains(&filed.as_str()),
        "the control filed an appeal and the queue did not show it — the empty read above proved \
         nothing: {body}"
    );
}

/// `appeal.rule` alone sees no evidence; adding `evidence.review` reveals it, labelled unverified.
#[tokio::test]
async fn evidence_appears_only_with_evidence_review_and_never_as_verified() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let owner = fresh_account(&mut conn, "ops-owner").await;
    let handle = format!("seller-{}", nanos());
    let filed = file_appeal(&mut conn, &handle, &["https://example.test/recording?t=1"]).await;

    let (holder, token) =
        ready_holder(&mut conn, "appeal-only", &[Scope::AppealRule], &owner).await;
    let path = format!("/v1/staff/appeals/{filed}");

    let (status, body) = send(&state, request("GET", &path, Some(&token), None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let payload = parse(&body);
    assert_eq!(
        payload["evidence"]["held"], false,
        "a session holding only appeal.rule must not receive the evidence block: {body}"
    );
    assert_eq!(payload["evidence"]["missing_scope"], "evidence.review");
    assert!(
        !body.contains("I was in the call"),
        "the seller's statement is evidence and must not appear without the scope: {body}"
    );

    // THE CONTROL: the same request, the same appeal, one more grant. If the evidence never
    // appeared, the assertion above would be passing on an empty record rather than on a gate.
    grant(&mut conn, &holder, Scope::EvidenceReview, &owner).await;
    let (status, body) = send(&state, request("GET", &path, Some(&token), None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let payload = parse(&body);
    assert_eq!(payload["evidence"]["held"], true, "{body}");
    assert!(body.contains("I was in the call"), "{body}");
    let link = &payload["evidence"]["links"][0];
    assert_eq!(
        link["url_as_submitted"],
        "https://example.test/recording?t=1"
    );
    assert_eq!(
        link["verified"], false,
        "D87: nothing may present link evidence as verified: {body}"
    );
}

/// A ruling records the outcome and moves no money — with a control that can see money move.
#[tokio::test]
async fn ruling_an_appeal_records_the_outcome_and_moves_no_money() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let owner = fresh_account(&mut conn, "ops-owner").await;
    let handle = format!("seller-{}", nanos());
    let filed = file_appeal(&mut conn, &handle, &[]).await;
    let (holder, token) =
        ready_holder(&mut conn, "appeal-rule", &[Scope::AppealRule], &owner).await;
    let path = format!("/v1/staff/appeals/{filed}");

    // Held to the end of the test: `before`, the ruling, `after` and the control that posts a
    // real entry all have to be one uninterrupted window. See LEDGER_MEASUREMENT.
    let _ledger_window = LEDGER_MEASUREMENT.lock().await;
    let before = ledger_entry_count(&mut conn).await;
    let (status, body) = send(
        &state,
        request(
            "POST",
            &path,
            Some(&token),
            Some(&json!({ "outcome": "upheld", "reason": "the recording shows the full hour" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let payload = parse(&body);
    assert_eq!(payload["outcome"], "upheld");
    assert_eq!(
        payload["discounts_refusal"], true,
        "D97 §2: an upheld appeal discounts the seller's refusal rate: {body}"
    );
    let after = ledger_entry_count(&mut conn).await;
    assert_eq!(
        before, after,
        "an appeal ruling wrote a ledger entry — D76 §3 and D97 §2 both forbid it"
    );

    // THE CONTROL for that equality: the same counter, a real entry, and it MUST move. Without
    // this the assertion above would pass against a count that is broken in both directions.
    post_one_ledger_entry(&mut conn).await;
    assert!(
        ledger_entry_count(&mut conn).await > after,
        "the ledger counter did not move when an entry was really posted — the no-money assertion \
         above measured nothing"
    );

    // The audit says which scope was relied on, and that no money moved.
    let audited: Vec<(String, String, String)> = sqlx::query(
        "SELECT scope, action, detail::text AS detail FROM staff_audit
          WHERE actor_id = $1 AND outcome = 'allowed' ORDER BY id",
    )
    .bind(&holder.id)
    .fetch_all(&mut *conn)
    .await
    .expect("audit")
    .iter()
    .map(|row| {
        (
            row.try_get("scope").expect("scope"),
            row.try_get("action").expect("action"),
            row.try_get("detail").expect("detail"),
        )
    })
    .collect();
    let ruling = audited
        .iter()
        .find(|(_, action, _)| action == "appeal.rule")
        .expect("the ruling is audited");
    assert_eq!(ruling.0, "appeal.rule", "the scope RELIED ON is recorded");
    assert!(
        ruling.2.contains("\"moved_money\": false"),
        "{:?}",
        ruling.2
    );

    // A second ruling on the same appeal is a conflict, not a silent overwrite of somebody's
    // decision.
    let (status, body) = send(
        &state,
        request(
            "POST",
            &path,
            Some(&token),
            Some(&json!({ "outcome": "declined", "reason": "changed my mind" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
}

/// A ruling with no reason, and an outcome that is not in the vocabulary, are both refused.
#[tokio::test]
async fn a_ruling_needs_a_known_outcome_and_a_reason() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let owner = fresh_account(&mut conn, "ops-owner").await;
    let filed = file_appeal(&mut conn, &format!("seller-{}", nanos()), &[]).await;
    let (_holder, token) =
        ready_holder(&mut conn, "appeal-bad", &[Scope::AppealRule], &owner).await;
    let path = format!("/v1/staff/appeals/{filed}");

    for body in [
        json!({ "outcome": "sort-of", "reason": "hmm" }),
        json!({ "outcome": "upheld", "reason": "   " }),
    ] {
        let (status, text) = send(&state, request("POST", &path, Some(&token), Some(&body))).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body} -> {text}");
    }

    // THE CONTROL: a well-formed ruling on the same appeal succeeds, so the two refusals above are
    // about the bodies rather than about a route that refuses everything.
    let (status, text) = send(
        &state,
        request(
            "POST",
            &path,
            Some(&token),
            Some(&json!({ "outcome": "declined", "reason": "no evidence was filed" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
}

// ── The ledger read ────────────────────────────────────────────────────────────────────────────

/// `ledger.read` opens the ledger; another scope does not, and the read is audited.
#[tokio::test]
async fn the_ledger_read_is_gated_by_its_own_scope() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let owner = fresh_account(&mut conn, "ops-owner").await;
    // Only around the write: this test never measures the global count, it just must not move
    // it while the appeal test is measuring. See LEDGER_MEASUREMENT.
    let ledger_window = LEDGER_MEASUREMENT.lock().await;
    post_one_ledger_entry(&mut conn).await;
    drop(ledger_window);

    // A holder of a DIFFERENT scope — the whole point of D26 §3's separation.
    let (_other, other_token) = ready_holder(
        &mut conn,
        "ledger-wrong",
        &[Scope::ModerationReview],
        &owner,
    )
    .await;
    let (status, body) = send(
        &state,
        request("GET", "/v1/staff/ledger/entries", Some(&other_token), None),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.contains("capability"), "{body}");

    // THE CONTROL.
    let (reader, token) =
        ready_holder(&mut conn, "ledger-read", &[Scope::LedgerRead], &owner).await;
    let (status, body) = send(
        &state,
        request("GET", "/v1/staff/ledger/entries", Some(&token), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let payload = parse(&body);
    assert!(
        !payload["entries"].as_array().expect("entries").is_empty(),
        "the control posted an entry and the read returned none: {body}"
    );
    assert_eq!(payload["read_only"], true);
    let first = &payload["entries"][0];
    assert!(first["postings"].is_array(), "{body}");

    let audited: i64 = sqlx::query(
        "SELECT count(*) AS n FROM staff_audit
          WHERE actor_id = $1 AND scope = 'ledger.read' AND outcome = 'allowed'",
    )
    .bind(&reader.id)
    .fetch_one(&mut *conn)
    .await
    .expect("audit")
    .try_get("n")
    .expect("n");
    assert_eq!(audited, 1, "reading the money record is itself audited");

    // A malformed filter is refused rather than silently ignored — the failure mode that answers
    // with the whole ledger under a heading claiming it was filtered.
    let (status, body) = send(
        &state,
        request(
            "GET",
            "/v1/staff/ledger/entries?since=last%20tuesday",
            Some(&token),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
}

// ── Suspension ─────────────────────────────────────────────────────────────────────────────────

/// Suspension refuses the money lanes and leaves reading alone (D78 §2) — with the before/after
/// pair that shows the refusal came from the suspension and not from the lane being shut anyway.
#[tokio::test]
async fn suspension_stops_the_money_lanes_and_leaves_reading_open() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let owner = fresh_account(&mut conn, "ops-owner").await;
    let (_staff, staff_token) =
        ready_holder(&mut conn, "suspender", &[Scope::AccountSuspend], &owner).await;

    // The subject: an ordinary account with an ordinary (public) session.
    let subject = fresh_account(&mut conn, "subject").await;
    let mut tx = conn.begin().await.expect("begin");
    let subject_session =
        ever_now_auth::create_session(&mut tx, &subject.id, OffsetDateTime::now_utc())
            .await
            .expect("session");
    tx.commit().await.expect("commit");
    let subject_token = subject_session.raw;

    let bid = json!({
        "bidder": subject.id,
        "amount_minor": 5_000,
        "currency": "USD",
        "idempotency_key": format!("staff-ops-{}", nanos()),
    });
    let bid_path = format!("/v1/sellers/nobody-{}/bids", nanos());

    // BEFORE: the lane refuses this bid for its own reasons (there is no such seller), but NOT
    // because the account is suspended. Without this half, the 403 below would be equally
    // consistent with a lane that refuses every bid.
    let (before_status, before_body) = send(
        &state,
        request("POST", &bid_path, Some(&subject_token), Some(&bid)),
    )
    .await;
    assert!(
        !before_body.contains("suspended"),
        "the lane already said 'suspended' before anything was suspended: {before_status} \
         {before_body}"
    );

    let (status, body) = send(
        &state,
        request(
            "POST",
            &format!("/v1/staff/accounts/{}/suspend", subject.id),
            Some(&staff_token),
            Some(&json!({ "suspended": true, "reason": "repeated non-attendance" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // AFTER: the same request, refused for the suspension, naming it.
    let (status, body) = send(
        &state,
        request("POST", &bid_path, Some(&subject_token), Some(&bid)),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.contains("suspended"), "{body}");

    // Reading stays open: a suspended person must still be able to see what happened to them.
    let (status, body) = send(&state, request("GET", "/v1/me", Some(&subject_token), None)).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "suspension must not close the read lanes (D78 §2 says it stops the buyer buying): {body}"
    );

    // Lifting it restores the lane to its pre-suspension answer.
    let (status, body) = send(
        &state,
        request(
            "POST",
            &format!("/v1/staff/accounts/{}/suspend", subject.id),
            Some(&staff_token),
            Some(&json!({ "suspended": false, "reason": "appeal upheld on the facts" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_status, body) = send(
        &state,
        request("POST", &bid_path, Some(&subject_token), Some(&bid)),
    )
    .await;
    assert!(!body.contains("suspended"), "the lift did not take: {body}");
}

/// A suspension needs a reason, and nobody may suspend themselves.
#[tokio::test]
async fn a_suspension_needs_a_reason_and_may_not_be_self_inflicted() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let owner = fresh_account(&mut conn, "ops-owner").await;
    let (staff, token) =
        ready_holder(&mut conn, "self-suspend", &[Scope::AccountSuspend], &owner).await;
    let subject = fresh_account(&mut conn, "subject").await;

    let (status, body) = send(
        &state,
        request(
            "POST",
            &format!("/v1/staff/accounts/{}/suspend", subject.id),
            Some(&token),
            Some(&json!({ "suspended": true, "reason": "" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    let (status, body) = send(
        &state,
        request(
            "POST",
            &format!("/v1/staff/accounts/{}/suspend", staff.id),
            Some(&token),
            Some(&json!({ "suspended": true, "reason": "testing" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.contains("your own account"), "{body}");

    // THE CONTROL: the same holder, the same shape, a different subject — admitted.
    let (status, body) = send(
        &state,
        request(
            "POST",
            &format!("/v1/staff/accounts/{}/suspend", subject.id),
            Some(&token),
            Some(&json!({ "suspended": true, "reason": "testing" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// The account read resolves a ULID, an address or a handle, and says whether the tier control
/// should be drawn at all.
#[tokio::test]
async fn the_account_read_resolves_three_kinds_of_identifier() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let owner = fresh_account(&mut conn, "ops-owner").await;
    let (_staff, token) =
        ready_holder(&mut conn, "acct-read", &[Scope::AccountSuspend], &owner).await;
    let subject = fresh_account(&mut conn, "subject").await;

    for needle in [
        subject.id.clone(),
        subject.email.clone().expect("a person has a mailbox"),
    ] {
        let (status, body) = send(
            &state,
            request(
                "GET",
                &format!("/v1/staff/accounts/{needle}"),
                Some(&token),
                None,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{needle} -> {body}");
        assert_eq!(parse(&body)["id"], subject.id, "{body}");
    }

    let (status, body) = send(
        &state,
        request(
            "GET",
            &format!("/v1/staff/accounts/{}", subject.id),
            Some(&token),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        parse(&body)["may_promote"],
        false,
        "this holder does not hold payout.promote, so the desk must not draw the control: {body}"
    );

    // THE CONTROL for that `false`: the same read by a holder who DOES hold it.
    let (_promoter, promoter_token) = ready_holder(
        &mut conn,
        "acct-read-promo",
        &[Scope::AccountSuspend, Scope::PayoutPromote],
        &owner,
    )
    .await;
    let (status, body) = send(
        &state,
        request(
            "GET",
            &format!("/v1/staff/accounts/{}", subject.id),
            Some(&promoter_token),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse(&body)["may_promote"], true, "{body}");

    // An unknown account is a 404, not an empty record that looks like a real one.
    let (status, body) = send(
        &state,
        request(
            "GET",
            "/v1/staff/accounts/nobody-at-all",
            Some(&token),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

// ── The payout tier ────────────────────────────────────────────────────────────────────────────

/// Promotion writes through the wallet plugin's store, refuses a rung outside D3's ladder, and is
/// a different capability from suspension.
#[tokio::test]
async fn the_payout_tier_moves_only_with_its_own_scope_and_only_on_d3s_ladder() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let owner = fresh_account(&mut conn, "ops-owner").await;
    let subject = fresh_account(&mut conn, "seller").await;
    let handle = format!("h{}", nanos() % 1_000_000_000);
    let mut tx = conn.begin().await.expect("begin");
    ever_now_auth::claim_handle(&mut tx, &subject.id, &handle)
        .await
        .expect("claim");
    tx.commit().await.expect("commit");

    // account.suspend does NOT imply payout.promote (D26 §3).
    let (_suspender, suspend_token) =
        ready_holder(&mut conn, "tier-wrong", &[Scope::AccountSuspend], &owner).await;
    let path = format!("/v1/staff/accounts/{}/payout-tier", subject.id);
    let (status, body) = send(
        &state,
        request(
            "POST",
            &path,
            Some(&suspend_token),
            Some(&json!({ "tier": 2, "reason": "long clean history" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    // THE CONTROL.
    let (_promoter, token) =
        ready_holder(&mut conn, "tier-right", &[Scope::PayoutPromote], &owner).await;
    let (status, body) = send(
        &state,
        request(
            "POST",
            &path,
            Some(&token),
            Some(&json!({ "tier": 2, "reason": "long clean history" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse(&body)["to"], 2, "{body}");

    // Written through the wallet's own store, so the wallet's own reader sees it.
    let stored = ever_now_plugin_wallet::store::tier(&mut conn, &handle)
        .await
        .expect("tier");
    assert_eq!(stored, 2, "the promotion did not reach p_wallet.seller");

    // A rung that is not on D3's ladder is refused by the plugin that owns the ladder.
    let (status, body) = send(
        &state,
        request(
            "POST",
            &path,
            Some(&token),
            Some(&json!({ "tier": 3, "reason": "inventing a rung" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // An account with no handle has no tier — a tier belongs to a seller.
    let handleless = fresh_account(&mut conn, "buyer-only").await;
    let (status, body) = send(
        &state,
        request(
            "POST",
            &format!("/v1/staff/accounts/{}/payout-tier", handleless.id),
            Some(&token),
            Some(&json!({ "tier": 1, "reason": "nope" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
}

// ── Every new route, one table ─────────────────────────────────────────────────────────────────

/// The whole surface at once: each route refuses a holder of the wrong scope, and admits the right
/// one. A per-route pair, because a single shared assertion would pass against a gate that refuses
/// everybody.
#[tokio::test]
async fn every_new_route_refuses_the_wrong_scope_and_admits_the_right_one() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let owner = fresh_account(&mut conn, "ops-owner").await;
    let subject = fresh_account(&mut conn, "subject").await;
    let filed = file_appeal(&mut conn, &format!("seller-{}", nanos()), &[]).await;

    // `scope.grant` is the wrong scope for every one of these, and holding it is not a shortcut to
    // any of them — spec 019 US7 AC5's "cannot imply itself from another scope", from the other
    // direction.
    let (_wrong, wrong_token) =
        ready_holder(&mut conn, "wrong-scope", &[Scope::ScopeGrant], &owner).await;

    let cases: &[(&str, String, Scope)] = &[
        ("GET", "/v1/staff/appeals".to_owned(), Scope::AppealRule),
        (
            "GET",
            format!("/v1/staff/appeals/{filed}"),
            Scope::AppealRule,
        ),
        (
            "GET",
            "/v1/staff/ledger/entries".to_owned(),
            Scope::LedgerRead,
        ),
        (
            "GET",
            format!("/v1/staff/accounts/{}", subject.id),
            Scope::AccountSuspend,
        ),
        (
            "GET",
            "/v1/staff/moderation".to_owned(),
            Scope::ModerationReview,
        ),
    ];

    for (method, path, scope) in cases {
        let (status, body) = send(&state, request(method, path, Some(&wrong_token), None)).await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "{path} admitted a holder of scope.grant: {body}"
        );

        let (_holder, token) = ready_holder(
            &mut conn,
            &format!("right-{}", scope.as_str().replace('.', "-")),
            &[*scope],
            &owner,
        )
        .await;
        let (status, body) = send(&state, request(method, path, Some(&token), None)).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "{path} refused the holder of {}: {body}",
            scope.as_str()
        );
    }
}

// ── spec 030 FR-005: a kind correction into or out of `team` ───────────────────────────────────

/// A seller account under a freshly-claimed handle.
async fn seller_account(conn: &mut PgConnection, label: &str) -> (Account, String) {
    let account = fresh_account(conn, label).await;
    let handle = format!("{label}-{}", nanos() % 1_000_000_000);
    let mut tx = conn.begin().await.expect("begin");
    ever_now_auth::claim_handle(&mut tx, &account.id, &handle)
        .await
        .expect("a handle");
    tx.commit().await.expect("commit");
    (account, handle)
}

/// One sold slot for `seller` — the fact FR-005 turns on.
async fn sold_slot(conn: &mut PgConnection, seller: &str) {
    sqlx::query(
        "INSERT INTO p_auction.listing (seller, block_nanos, floor_minor, currency)
         VALUES ($1, 3600000000000, 5000, 'USD')",
    )
    .bind(seller)
    .execute(&mut *conn)
    .await
    .expect("listing");
    let round = format!("round-{}", nanos());
    sqlx::query(
        "INSERT INTO p_auction.round
             (id, seller, block_nanos, floor_minor, currency, status, opened_at, scheduled_close,
              hard_cap, leader_bidder, leader_amount_minor, leader_charged_minor,
              leader_money_ref, leader_placed_at)
         VALUES ($1, $2, 3600000000000, 5000, 'USD', 'open', now(), now() + interval '1 hour',
                 now() + interval '2 hours', 'some-buyer', 9000, 9450, 'test-hold', now())",
    )
    .bind(&round)
    .bind(seller)
    .execute(&mut *conn)
    .await
    .expect("round");
    sqlx::query(
        "INSERT INTO p_auction.slot
             (id, seller, round_id, buyer, amount_minor, currency, start_at, end_at, status)
         VALUES ($1, $2, $3, 'some-buyer', 9000, 'USD', now() + interval '2 hours',
                 now() + interval '3 hours', 'scheduled')",
    )
    .bind(format!("slot-{}", nanos()))
    .bind(seller)
    .bind(&round)
    .execute(&mut *conn)
    .await
    .expect("slot");
}

/// **A7.** Staff may not move a seller who has sold time into `team`; the same correction for a
/// seller with no sale goes through, and a human → agent correction for the seller WITH a sale
/// still goes through as it always has. Three arms, so the refusal is provably about `team` and
/// about the sale, and about nothing else.
#[tokio::test]
async fn a_kind_correction_into_team_is_refused_once_the_seller_has_sold() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let owner = fresh_account(&mut conn, "kind-owner").await;
    let (_holder, token) =
        ready_holder(&mut conn, "kind-staff", &[Scope::SellerKindCorrect], &owner).await;
    let correct = |id: &str, kind: &str| {
        request(
            "POST",
            &format!("/v1/staff/accounts/{id}/seller-kind"),
            Some(&token),
            Some(&json!({ "kind": kind, "reason": "declared wrongly at sign-up" })),
        )
    };

    let (sold, sold_handle) = seller_account(&mut conn, "sold").await;
    sold_slot(&mut conn, &sold_handle).await;
    let (status, body) = send(&state, correct(&sold.id, "team")).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body.contains("into or out of team"), "{body}");

    // Control 1: human ↔ agent for the same seller is today's behaviour.
    let (status, body) = send(&state, correct(&sold.id, "agent")).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Control 2: into team for a seller who has sold nothing.
    let (fresh, _) = seller_account(&mut conn, "unsold").await;
    let (status, body) = send(&state, correct(&fresh.id, "team")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse(&body)["to"], "team");
}

/// **A7, the other direction, and what a correction out of `team` leaves behind.** Out of `team` is
/// refused once the seller has sold, exactly like into it; for a team with no sale it goes through
/// and takes the member list with it, so a later correction back into `team` does not resurrect it.
#[tokio::test]
async fn a_correction_out_of_team_is_refused_after_a_sale_and_clears_the_list_before_one() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let owner = fresh_account(&mut conn, "kind-owner2").await;
    let (_holder, token) = ready_holder(
        &mut conn,
        "kind-staff2",
        &[Scope::SellerKindCorrect],
        &owner,
    )
    .await;
    let correct = |id: &str, kind: &str| {
        request(
            "POST",
            &format!("/v1/staff/accounts/{id}/seller-kind"),
            Some(&token),
            Some(&json!({ "kind": kind, "reason": "declared wrongly at sign-up" })),
        )
    };

    // A team with a sale cannot leave `team`.
    let (sold, sold_handle) = seller_account(&mut conn, "soldteam").await;
    let (status, body) = send(&state, correct(&sold.id, "team")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    sold_slot(&mut conn, &sold_handle).await;
    let (status, body) = send(&state, correct(&sold.id, "human")).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body.contains("into or out of team"), "{body}");

    // An unknown kind is refused as one, never as a team move.
    let (status, body) = send(&state, correct(&sold.id, "robot")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // A team with no sale: out of `team` goes through and the list goes with it.
    let (fresh, fresh_handle) = seller_account(&mut conn, "listteam").await;
    let (status, body) = send(&state, correct(&fresh.id, "team")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    sqlx::query(
        "INSERT INTO p_profiles.team_member (team_handle, position, display_name, member_kind)
         VALUES ($1, 0, 'Ana', 'human')",
    )
    .bind(&fresh_handle)
    .execute(&mut *conn)
    .await
    .expect("a member");
    let (status, body) = send(&state, correct(&fresh.id, "human")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let left: i64 =
        sqlx::query_scalar("SELECT count(*) FROM p_profiles.team_member WHERE team_handle = $1")
            .bind(&fresh_handle)
            .fetch_one(&mut *conn)
            .await
            .expect("count");
    assert_eq!(
        left, 0,
        "a correction out of team takes the member list with it"
    );
}

// ── the seller's kind lock on the correction (spec 032) ──────────────────────────────────────────

/// Whether some transaction is queued on `handle`'s kind lock right now. An advisory lock on a
/// `bigint` key is listed with its high half in `classid`, its low half in `objid` and
/// `objsubid = 1`.
async fn queued_on_kind_lock(pool: &PgPool, handle: &str) -> bool {
    let waiting: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_locks
          WHERE locktype = 'advisory' AND NOT granted AND objsubid = 1
            AND classid::bigint = (hashtextextended($1, 0) >> 32) & 4294967295
            AND objid::bigint = hashtextextended($1, 0) & 4294967295",
    )
    .bind(ever_now_checkout::seller_kind::hold_key(handle))
    .fetch_one(pool)
    .await
    .expect("pg_locks");
    waiting > 0
}

/// Fails the test unless `request` is still pending and queued on `handle`'s kind lock within ten
/// seconds: a request that finished first did not interleave with the change held open, and its
/// answer then proves nothing about the lock.
async fn assert_queued<T>(pool: &PgPool, handle: &str, request: &tokio::task::JoinHandle<T>) {
    for _ in 0..100 {
        assert!(
            !request.is_finished(),
            "the correction finished while the claim was still uncommitted: it did not wait on \
             `{handle}`'s kind lock"
        );
        if queued_on_kind_lock(pool, handle).await {
            assert!(
                !request.is_finished(),
                "still waiting when the claim commits"
            );
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("the correction never queued on `{handle}`'s kind lock");
}

/// **A correction waits for a claim in flight, and records what the claim left.** Staff's
/// `correct_kind` takes the seller's kind lock before it reads what the public is told (`before`,
/// the audit's `from_effective` and FR-005's team-move check), so a claim committing meanwhile —
/// here its tenure row, written under the lock a booking takes — is in what the correction records:
/// `from_effective: "human"` from the boards. Without the lock the correction would not wait, and
/// would record the seller as nobody had described them.
///
/// The control: the same correction with nothing in flight, for a seller with no card and no
/// board, records no prior kind at all.
#[tokio::test]
async fn a_kind_correction_waits_for_a_claim_in_flight_and_records_what_it_left() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let owner = fresh_account(&mut conn, "lock-owner").await;
    let (_holder, token) =
        ready_holder(&mut conn, "lock-staff", &[Scope::SellerKindCorrect], &owner).await;
    let correct = |id: &str| {
        request(
            "POST",
            &format!("/v1/staff/accounts/{id}/seller-kind"),
            Some(&token),
            Some(&json!({ "kind": "agent", "reason": "an operator listed a bot as a person" })),
        )
    };

    let (unranked, _) = seller_account(&mut conn, "lockcalm").await;
    let (status, body) = send(&state, correct(&unranked.id)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(parse(&body)["from_effective"], Value::Null, "{body}");

    let (racing, handle) = seller_account(&mut conn, "lockrace").await;
    let mut tx = conn.begin().await.expect("begin");
    ever_now_checkout::seller_kind::hold(&mut tx, &handle)
        .await
        .expect("the lock");
    sqlx::query(
        "INSERT INTO p_ranks.tenure (seller, tag, locale, market, ranked_since, last_claimed_at)
         VALUES ($1, $2, '', 'human', now(), now())",
    )
    .bind(&handle)
    .bind(format!("lockrace-{}", nanos()))
    .execute(&mut *tx)
    .await
    .expect("the claim's tenure");
    let correcting = {
        let (state, call) = (state.clone(), correct(&racing.id));
        tokio::spawn(async move { send(&state, call).await })
    };
    assert_queued(&pool, &handle, &correcting).await;
    tx.commit().await.expect("commit");

    let (status, body) = correcting.await.expect("the correction");
    assert_eq!(status, StatusCode::OK, "{body}");
    let answer = parse(&body);
    assert_eq!(answer["from_effective"], "human", "{body}");
    assert_eq!(answer["from_source"], "boards", "{body}");
    assert_eq!(answer["to"], "agent", "{body}");
}
