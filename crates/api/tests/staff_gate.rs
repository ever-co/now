// SPDX-License-Identifier: Apache-2.0
//! The staff gate over HTTP: what `require_scope` admits, what it refuses, and what it records.
//!
//! Driven through the assembled router with `oneshot`, for the reason `require_auth.rs` gives: the
//! posture under test lives on `AppState`, and flipping a process-wide environment variable would
//! decide the posture of whichever parallel test happened to be mid-flight.
//!
//! **Every refusal here is paired with the same request succeeding under the condition that is
//! supposed to admit it.** A `403` on its own proves only that something went wrong; it is equally
//! consistent with a gate that refuses everyone, which is the way an authorisation suite passes
//! while enforcing nothing.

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
use ever_now_db::{PgPool, apply as apply_migrations, connect};
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use sqlx::{Acquire as _, PgConnection, Row as _};
use time::{Duration, OffsetDateTime};
use tower::ServiceExt as _;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the staff gate is a security path"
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
    SeedKey::from_base64(&base64::engine::general_purpose::STANDARD.encode([23_u8; 32]))
        .expect("a 32-byte key")
}

/// The state a real staff deployment has: a database and a second-factor key.
async fn staff_state() -> Option<(AppState, PgPool)> {
    let pool = pool().await?;
    let state = AppState::new(Hub::new())
        .with_pool(pool.clone())
        .with_totp_key(Some(key()));
    Some((state, pool))
}

fn unique_email(label: &str) -> String {
    // A clock alone is not unique. Tests in one binary run CONCURRENTLY, so two calls can read
    // the same nanosecond — and then two ids a test believes are distinct are one id, the second
    // insert fails on a key it believed was fresh, and the failure reads as a product defect.
    //
    // 🔴 The counter is a SEPARATE FIELD, not added to the clock. Adding it looked right and is
    // not: a sum is one number two different pairs can reach — a call at tick T with counter 5
    // and a call at tick T+2 with counter 3 render the same string. A concurrency test meets it
    // only by chance (2 in 2000), so it can pass a test written to prove it cannot happen.
    //
    // Rendered side by side the pair is injective, because the counter alone already is: every
    // caller gets its own value from one atomic. The clock is what keeps ids fresh across RUNS;
    // the counter is what keeps them distinct within one.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{label}-{nanos}-{seq}@example.test")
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

/// Enrols a factor through the store and marks one session as having presented it — the state a
/// holder is in after walking the 2FA routes. Those routes have their own test below.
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

/// A holder who is fully ready to act: grant, factor enrolled, factor presented on this session.
async fn ready_holder(
    conn: &mut PgConnection,
    label: &str,
    scope: Scope,
    granter: &Account,
) -> (Account, String) {
    let account = fresh_account(conn, label).await;
    grant(conn, &account, scope, granter).await;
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
    let bytes = axum::body::to_bytes(response.into_body(), 256 * 1024)
        .await
        .expect("a response body");
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

async fn audit_rows(conn: &mut PgConnection, actor_id: &str) -> Vec<(String, String, String)> {
    sqlx::query("SELECT scope, action, outcome FROM staff_audit WHERE actor_id = $1 ORDER BY id")
        .bind(actor_id)
        .fetch_all(&mut *conn)
        .await
        .expect("audit rows")
        .iter()
        .map(|row| {
            (
                row.try_get::<String, _>("scope").expect("scope"),
                row.try_get::<String, _>("action").expect("action"),
                row.try_get::<String, _>("outcome").expect("outcome"),
            )
        })
        .collect()
}

/// A deployment that cannot verify a second factor must not serve a surface that depends on one.
/// The refusal is a `404` — indistinguishable from the routes not existing — rather than a `503`
/// that advertises an admin API to anyone who probes for it.
#[tokio::test]
async fn the_staff_surface_is_absent_without_a_second_factor_key() {
    let Some(pool) = pool().await else { return };
    let closed = AppState::new(Hub::new()).with_pool(pool.clone());
    assert!(closed.totp_key.is_none(), "the premise: no key configured");

    for (method, path) in [
        ("GET", "/v1/staff/me"),
        ("GET", "/v1/staff/scopes"),
        ("POST", "/v1/staff/2fa/enrol"),
    ] {
        let (status, _body) = send(&closed, request(method, path, None, None)).await;
        assert_eq!(
            status,
            StatusCode::NOT_FOUND,
            "{method} {path} must not exist without a key"
        );
    }

    // The control: the very same paths are served once a key is present. Without it, a router
    // that had simply lost these routes would pass the assertions above.
    let open = closed.with_totp_key(Some(key()));
    let (status, _body) = send(&open, request("GET", "/v1/staff/me", None, None)).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "with a key the route exists and asks for a session, rather than 404"
    );
}

/// D97 §1's enrol-before-effect, at the gate: a granted scope does nothing until the factor is
/// enrolled. This is what stops the hand bootstrap creating an unprotected privileged account.
#[tokio::test]
async fn a_grant_is_inert_until_the_second_factor_is_enrolled() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let granter = fresh_account(&mut conn, "inert-granter").await;
    let holder = fresh_account(&mut conn, "inert").await;
    grant(&mut conn, &holder, Scope::ScopeGrant, &granter).await;
    let token = admin_session(&mut conn, &holder).await;

    let (status, body) = send(
        &state,
        request("GET", "/v1/staff/scopes", Some(&token), None),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "got: {body}");
    assert!(body.contains("inert"), "the refusal must say why: {body}");

    // The desk's own page IS reachable in this state, deliberately: it is the page that explains
    // it (judge finding 13). A gate that refused here would send its only user to the database.
    let (status, body) = send(&state, request("GET", "/v1/staff/me", Some(&token), None)).await;
    assert_eq!(status, StatusCode::OK, "got: {body}");
    assert!(body.contains("\"effective\":false"), "got: {body}");
    assert!(body.contains("\"enrolled\":false"), "got: {body}");

    // The control: enrol and present the factor, and the same request works.
    enrol_and_present(&mut conn, &holder, &token).await;
    let (status, body) = send(
        &state,
        request("GET", "/v1/staff/scopes", Some(&token), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "got: {body}");
    assert!(body.contains("\"vocabulary\""), "got: {body}");
}

/// D26 §4 made structural: a session minted on the public origin can never act here, whatever
/// grants its account holds and whatever factor it has presented.
#[tokio::test]
async fn a_public_origin_session_can_never_act_on_the_staff_surface() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let granter = fresh_account(&mut conn, "aud-granter").await;
    let (holder, admin_token) =
        ready_holder(&mut conn, "audience", Scope::ScopeGrant, &granter).await;

    // The same account, same grants, same enrolled factor — but a session from `now.ever.co`.
    let mut tx = conn.begin().await.expect("begin");
    let public = ever_now_auth::create_session(&mut tx, &holder.id, OffsetDateTime::now_utc())
        .await
        .expect("public session");
    mark_session_verified(&mut tx, &public.raw, OffsetDateTime::now_utc())
        .await
        .expect("mark");
    tx.commit().await.expect("commit");

    let (status, body) = send(
        &state,
        request("GET", "/v1/staff/scopes", Some(&public.raw), None),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "got: {body}");
    assert!(body.contains("admin origin"), "got: {body}");

    // The control: the admin-origin session for the same account works.
    let (status, body) = send(
        &state,
        request("GET", "/v1/staff/scopes", Some(&admin_token), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "got: {body}");

    let denials = audit_rows(&mut conn, &holder.id).await;
    assert!(
        denials
            .iter()
            .any(|(scope, _, outcome)| scope == "scope.grant" && outcome == "denied"),
        "the refusal is recorded under the scope it was relying on: {denials:?}"
    );
}

/// D82 §2: `scope.grant` is implied by no other capability. A holder of everything else still
/// cannot grant.
#[tokio::test]
async fn a_holder_without_grant_administration_cannot_grant() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let granter = fresh_account(&mut conn, "noscope-granter").await;
    let subject = fresh_account(&mut conn, "noscope-subject").await;
    let (holder, token) =
        ready_holder(&mut conn, "noscope", Scope::ModerationReview, &granter).await;
    // Everything EXCEPT grant administration, so the refusal cannot be "this account has nothing".
    for scope in [
        Scope::RefundIssue,
        Scope::LedgerRead,
        Scope::AccountSuspend,
        Scope::AppealRule,
        Scope::EvidenceReview,
        Scope::PayoutPromote,
        Scope::HandleRelease,
    ] {
        grant(&mut conn, &holder, scope, &granter).await;
    }

    let body = json!({ "account_id": subject.id, "scope": "ledger.read", "granted": true });
    let (status, text) = send(
        &state,
        request("POST", "/v1/staff/scopes", Some(&token), Some(&body)),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "got: {text}");

    let live: i64 = sqlx::query(
        "SELECT count(*)::bigint AS n FROM account_scope WHERE account_id = $1 AND revoked_at IS NULL",
    )
    .bind(&subject.id)
    .fetch_one(&mut *conn)
    .await
    .expect("query")
    .try_get("n")
    .expect("n");
    assert_eq!(live, 0, "the refused grant must not have landed");

    // The control: give this holder `scope.grant` and the identical request succeeds.
    grant(&mut conn, &holder, Scope::ScopeGrant, &granter).await;
    let (status, text) = send(
        &state,
        request("POST", "/v1/staff/scopes", Some(&token), Some(&body)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "got: {text}");
    assert!(text.contains("\"changed\":true"), "got: {text}");
}

/// Spec 019 US7 AC5: *"Grant administration cannot self-grant."* Without this, its holder is one
/// request from all nine and D26 §3's separation collapses to a single hop.
#[tokio::test]
async fn grant_administration_cannot_grant_itself_more() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let granter = fresh_account(&mut conn, "self-granter").await;
    let other = fresh_account(&mut conn, "self-other").await;
    let (holder, token) = ready_holder(&mut conn, "self", Scope::ScopeGrant, &granter).await;

    let self_grant = json!({ "account_id": holder.id, "scope": "ledger.read", "granted": true });
    let (status, text) = send(
        &state,
        request("POST", "/v1/staff/scopes", Some(&token), Some(&self_grant)),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "got: {text}");
    assert!(text.contains("own holder"), "got: {text}");

    let escalated: i64 = sqlx::query(
        "SELECT count(*)::bigint AS n FROM account_scope
          WHERE account_id = $1 AND scope = 'ledger.read' AND revoked_at IS NULL",
    )
    .bind(&holder.id)
    .fetch_one(&mut *conn)
    .await
    .expect("query")
    .try_get("n")
    .expect("n");
    assert_eq!(escalated, 0, "no self-escalation may land");

    let rows = audit_rows(&mut conn, &holder.id).await;
    assert!(
        rows.iter()
            .any(|(scope, action, outcome)| scope == "scope.grant"
                && action == "scope.self"
                && outcome == "denied"),
        "the attempt must be visible in the audit: {rows:?}"
    );

    // The control: the SAME grant to a DIFFERENT account is admitted, so the refusal is about
    // self-grant and not about the route being broken.
    let other_grant = json!({ "account_id": other.id, "scope": "ledger.read", "granted": true });
    let (status, text) = send(
        &state,
        request("POST", "/v1/staff/scopes", Some(&token), Some(&other_grant)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "got: {text}");

    // Revocation of one's own scope is refused by the same rule — the escape hatch a holder might
    // reach for to "test" the gate is closed in both directions.
    let self_revoke = json!({ "account_id": holder.id, "scope": "scope.grant", "granted": false });
    let (status, _text) = send(
        &state,
        request("POST", "/v1/staff/scopes", Some(&token), Some(&self_revoke)),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

/// D82 §3, counted: one audited action, one row. And an action that does not happen leaves none.
#[tokio::test]
async fn every_gated_action_writes_exactly_one_audit_row() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let granter = fresh_account(&mut conn, "count-granter").await;
    let subject = fresh_account(&mut conn, "count-subject").await;
    let (holder, token) = ready_holder(&mut conn, "count", Scope::ScopeGrant, &granter).await;

    assert!(
        audit_rows(&mut conn, &holder.id).await.is_empty(),
        "the premise: setup writes no audit rows, so the counts below mean what they say"
    );

    let (status, _) = send(
        &state,
        request("GET", "/v1/staff/scopes", Some(&token), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let after_read = audit_rows(&mut conn, &holder.id).await;
    assert_eq!(
        after_read.len(),
        1,
        "a scope-gated READ is an action too: {after_read:?}"
    );
    assert_eq!(
        after_read[0],
        ("scope.grant".into(), "scope.list".into(), "allowed".into())
    );

    let body = json!({ "account_id": subject.id, "scope": "appeal.rule", "granted": true });
    let (status, _) = send(
        &state,
        request("POST", "/v1/staff/scopes", Some(&token), Some(&body)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let after_write = audit_rows(&mut conn, &holder.id).await;
    assert_eq!(after_write.len(), 2, "exactly one more: {after_write:?}");
    assert_eq!(
        after_write[1],
        ("scope.grant".into(), "scope.grant".into(), "allowed".into())
    );

    // An action that is refused before it happens writes a DENIED row, never an allowed one — the
    // failure mode of a gate that pre-writes its audit.
    let unknown = json!({ "account_id": subject.id, "scope": "not.a.capability", "granted": true });
    let (status, _) = send(
        &state,
        request("POST", "/v1/staff/scopes", Some(&token), Some(&unknown)),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let after_bad = audit_rows(&mut conn, &holder.id).await;
    assert_eq!(after_bad.len(), 3, "{after_bad:?}");
    assert_eq!(
        after_bad[2].2, "denied",
        "a refused action is not an allowed one"
    );
    assert_eq!(
        after_bad.iter().filter(|row| row.2 == "allowed").count(),
        2,
        "the allowed rows are exactly the two actions that happened"
    );
}

/// An unauthenticated probe gets telemetry, not an actor-attributed record: there is no actor to
/// attribute it to, and inventing one would be a lie in the log.
///
/// The probes below include a **near-miss of a real session token** for an account that is fully
/// ready to act. That is the shape a mis-attribution would take — a lookup that failed but was
/// booked against the account it nearly matched — and asserting on *that account's* rows keeps the
/// test scoped, which a table-wide count is not: the suite runs in parallel and another test's
/// legitimate audit row would land between two global counts.
#[tokio::test]
async fn an_unauthenticated_probe_writes_no_audit_row() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let granter = fresh_account(&mut conn, "probe-granter").await;
    let (holder, real) = ready_holder(&mut conn, "probe", Scope::ScopeGrant, &granter).await;

    let near_miss = format!("{real}0");
    for token in [None, Some("not-a-real-token"), Some(near_miss.as_str())] {
        let (status, _body) = send(&state, request("GET", "/v1/staff/scopes", token, None)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    assert!(
        audit_rows(&mut conn, &holder.id).await.is_empty(),
        "an anonymous probe attributes nothing to anybody, least of all to the account whose \
         token it almost had"
    );

    // The control: the SAME route with the real token does write a row, so the emptiness above is
    // about the probes and not about auditing being switched off.
    let (status, _body) = send(
        &state,
        request("GET", "/v1/staff/scopes", Some(&real), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(audit_rows(&mut conn, &holder.id).await.len(), 1);
}

/// The staff TTL is enforced **at use**, not only at mint.
///
/// This is the case the second check exists for: a scope granted after a long-lived session was
/// minted must not inherit that session's life. The session row below is deliberately still
/// live — `expires_at` is in the future — and the request is refused anyway.
#[tokio::test]
async fn a_session_older_than_the_staff_ttl_is_refused_while_still_unexpired() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let granter = fresh_account(&mut conn, "ttl-granter").await;
    let (holder, token) = ready_holder(&mut conn, "ttlgate", Scope::ScopeGrant, &granter).await;

    // The control first: as minted, it works.
    let (status, _) = send(
        &state,
        request("GET", "/v1/staff/scopes", Some(&token), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "the premise: this session works");

    // Age it past the staff TTL while leaving `expires_at` far in the future, which is exactly the
    // shape a session minted before a grant would have.
    let aged = OffsetDateTime::now_utc() - ever_now_auth::STAFF_SESSION_TTL - Duration::hours(1);
    sqlx::query("UPDATE session SET created_at = $2, expires_at = $3 WHERE account_id = $1")
        .bind(&holder.id)
        .bind(aged)
        .bind(OffsetDateTime::now_utc() + Duration::days(30))
        .execute(&mut *conn)
        .await
        .expect("age the session");

    let (status, body) = send(
        &state,
        request("GET", "/v1/staff/scopes", Some(&token), None),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "got: {body}");
    assert!(body.contains("twelve-hour"), "got: {body}");
}

/// What an authenticator holding the seed `stored` selects would show now.
async fn code_from(conn: &mut sqlx::PgConnection, account: &str, stored: &'static str) -> String {
    let (cipher, nonce): (Vec<u8>, Vec<u8>) = sqlx::query_as(stored)
        .bind(account)
        .fetch_one(conn)
        .await
        .expect("a stored seed");
    let seed = key().open(account, &cipher, &nonce).expect("open");
    let unix = u64::try_from(OffsetDateTime::now_utc().unix_timestamp()).unwrap();
    totp::code_at(&seed, totp::step_at(unix))
}

/// Re-enrolling over a live factor is the total-bypass path if it is left ungated: take the
/// mailbox, sign in, enrol your own authenticator, hold every scope.
#[tokio::test]
async fn re_enrolment_over_a_live_factor_needs_a_session_that_presented_it() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let granter = fresh_account(&mut conn, "reenrol-granter").await;
    let holder = fresh_account(&mut conn, "reenrol").await;
    grant(&mut conn, &holder, Scope::ModerationReview, &granter).await;

    // First enrolment, entirely over HTTP: reachable with a grant and no factor at all, which is
    // the deadlock `require_scope_grant` exists to break.
    let first = admin_session(&mut conn, &holder).await;
    let (status, body) = send(
        &state,
        request("POST", "/v1/staff/2fa/enrol", Some(&first), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "got: {body}");
    let enrolment: Value = serde_json::from_str(&body).expect("json");
    let codes: Vec<String> = enrolment["recovery_codes"]
        .as_array()
        .expect("codes")
        .iter()
        .map(|code| code.as_str().expect("string").to_owned())
        .collect();
    assert_eq!(codes.len(), 10, "D99 §1 mints ten, shown once");

    let code = code_from(
        &mut conn,
        &holder.id,
        "SELECT secret_cipher, secret_nonce FROM account_totp WHERE account_id = $1",
    )
    .await;

    // Acknowledgement is required before enrolment completes (D99 §1).
    let (status, _) = send(
        &state,
        request(
            "POST",
            "/v1/staff/2fa/enrol/confirm",
            Some(&first),
            Some(&json!({ "code": code, "codes_acknowledged": false })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let (status, body) = send(
        &state,
        request(
            "POST",
            "/v1/staff/2fa/enrol/confirm",
            Some(&first),
            Some(&json!({ "code": code, "codes_acknowledged": true })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "got: {body}");

    // Now the attack: a SECOND admin session — an inbox compromise gets one — tries to enrol its
    // own authenticator over the live factor.
    let attacker = admin_session(&mut conn, &holder).await;
    let (status, body) = send(
        &state,
        request("POST", "/v1/staff/2fa/enrol", Some(&attacker), None),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "got: {body}");
    assert!(
        !body.contains("recovery_codes"),
        "a refused enrolment must not leak a new seed or codes: {body}"
    );

    // The control: the session that DID present the factor may re-enrol.
    let (status, body) = send(
        &state,
        request("POST", "/v1/staff/2fa/enrol", Some(&first), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "got: {body}");

    // …and nothing it holds changes until the new factor is confirmed: the one it presented is
    // still the factor.
    let (status, body) = send(&state, request("GET", "/v1/staff/me", Some(&first), None)).await;
    assert_eq!(status, StatusCode::OK, "got: {body}");
    assert!(
        body.contains("\"presented_on_this_session\":true"),
        "got: {body}"
    );
    assert!(body.contains("\"effective\":true"), "got: {body}");

    // Confirmed from another session, the swap de-authenticates this one. A session that stayed
    // authorised across a seed change would be authorised against a seed it has never seen.
    let code = code_from(
        &mut conn,
        &holder.id,
        "SELECT pending_cipher, pending_nonce FROM account_totp WHERE account_id = $1",
    )
    .await;
    let second_browser = admin_session(&mut conn, &holder).await;
    let (status, body) = send(
        &state,
        request(
            "POST",
            "/v1/staff/2fa/enrol/confirm",
            Some(&second_browser),
            Some(&json!({ "code": code, "codes_acknowledged": true })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "got: {body}");
    let (status, body) = send(&state, request("GET", "/v1/staff/me", Some(&first), None)).await;
    assert_eq!(status, StatusCode::OK, "got: {body}");
    assert!(
        body.contains("\"presented_on_this_session\":false"),
        "got: {body}"
    );
    assert!(body.contains("\"effective\":false"), "got: {body}");
}

/// A recovery code re-authenticates the session and forces re-enrolment; the old codes die with
/// the old seed.
#[tokio::test]
async fn recovery_re_authenticates_and_forces_a_new_factor() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let granter = fresh_account(&mut conn, "rec-granter").await;
    let holder = fresh_account(&mut conn, "rec").await;
    grant(&mut conn, &holder, Scope::LedgerRead, &granter).await;
    let token = admin_session(&mut conn, &holder).await;

    let (status, body) = send(
        &state,
        request("POST", "/v1/staff/2fa/enrol", Some(&token), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "got: {body}");
    let codes: Vec<String> = serde_json::from_str::<Value>(&body).expect("json")["recovery_codes"]
        .as_array()
        .expect("codes")
        .iter()
        .map(|code| code.as_str().expect("string").to_owned())
        .collect();

    let seed_key = key();
    let row =
        sqlx::query("SELECT secret_cipher, secret_nonce FROM account_totp WHERE account_id = $1")
            .bind(&holder.id)
            .fetch_one(&mut *conn)
            .await
            .expect("factor");
    let seed = seed_key
        .open(
            &holder.id,
            &row.try_get::<Vec<u8>, _>("secret_cipher").expect("cipher"),
            &row.try_get::<Vec<u8>, _>("secret_nonce").expect("nonce"),
        )
        .expect("open");
    let now = OffsetDateTime::now_utc();
    let code = totp::code_at(
        &seed,
        totp::step_at(u64::try_from(now.unix_timestamp()).unwrap()),
    );
    let (status, _) = send(
        &state,
        request(
            "POST",
            "/v1/staff/2fa/enrol/confirm",
            Some(&token),
            Some(&json!({ "code": code, "codes_acknowledged": true })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // A wrong recovery code is refused — the control for the acceptance below.
    let (status, _) = send(
        &state,
        request(
            "POST",
            "/v1/staff/2fa/recover",
            Some(&token),
            Some(&json!({ "code": "AAAAAAAA-BBBBBBBB-CCCCCCCC-DDDDDDDD" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, body) = send(
        &state,
        request(
            "POST",
            "/v1/staff/2fa/recover",
            Some(&token),
            Some(&json!({ "code": codes[0] })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "got: {body}");
    assert!(body.contains("must_reenrol"), "got: {body}");

    // The factor is gone, so the scope is inert again — recovery restores access to ENROL, not to
    // the capability.
    let (status, body) = send(&state, request("GET", "/v1/staff/me", Some(&token), None)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"enrolled\":false"), "got: {body}");
    assert!(body.contains("\"effective\":false"), "got: {body}");

    // And the recovered session may now enrol a fresh factor, which is the whole point of it.
    let (status, body) = send(
        &state,
        request("POST", "/v1/staff/2fa/enrol", Some(&token), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "got: {body}");
}

/// An account with no grant at all is not staff, whatever origin its session came from. Spec 019
/// US7 AC2: zero grants means no admin access, and there is no bit that says otherwise.
#[tokio::test]
async fn an_account_with_no_grant_is_not_staff() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let nobody = fresh_account(&mut conn, "nobody").await;
    let token = admin_session(&mut conn, &nobody).await;

    for path in ["/v1/staff/me", "/v1/staff/scopes", "/v1/staff/2fa/enrol"] {
        let method = if path.ends_with("enrol") {
            "POST"
        } else {
            "GET"
        };
        let (status, body) = send(&state, request(method, path, Some(&token), None)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path} got: {body}");
    }

    // The control: one grant, and the desk opens (still inert, but reachable).
    let granter = fresh_account(&mut conn, "nobody-granter").await;
    grant(&mut conn, &nobody, Scope::EvidenceReview, &granter).await;
    let (status, body) = send(&state, request("GET", "/v1/staff/me", Some(&token), None)).await;
    assert_eq!(status, StatusCode::OK, "got: {body}");
    assert!(body.contains("evidence.review"), "got: {body}");
}

// ── the factor's failure budget, over HTTP ─────────────────────────────────────────────────────

/// The factor's failure counter and lock, read from the row rather than inferred from a status.
async fn factor_counter(
    conn: &mut PgConnection,
    account_id: &str,
) -> (i32, Option<OffsetDateTime>) {
    let row =
        sqlx::query("SELECT failed_attempts, locked_until FROM account_totp WHERE account_id = $1")
            .bind(account_id)
            .fetch_one(&mut *conn)
            .await
            .expect("an enrolled factor");
    (
        row.try_get("failed_attempts").expect("failed_attempts"),
        row.try_get("locked_until").expect("locked_until"),
    )
}

/// This account's stored seed, decrypted the way the API decrypts it.
async fn stored_seed(conn: &mut PgConnection, account_id: &str) -> Vec<u8> {
    let row =
        sqlx::query("SELECT secret_cipher, secret_nonce FROM account_totp WHERE account_id = $1")
            .bind(account_id)
            .fetch_one(&mut *conn)
            .await
            .expect("a stored factor");
    key()
        .open(
            account_id,
            &row.try_get::<Vec<u8>, _>("secret_cipher").expect("cipher"),
            &row.try_get::<Vec<u8>, _>("secret_nonce").expect("nonce"),
        )
        .expect("open")
}

/// A code the authenticator will show NEXT — inside the skew window, and one step beyond whatever
/// enrolment already spent, so it is accepted rather than refused as a replay.
async fn next_code(conn: &mut PgConnection, account_id: &str) -> String {
    let seed = stored_seed(conn, account_id).await;
    let now = u64::try_from(OffsetDateTime::now_utc().unix_timestamp()).unwrap();
    totp::code_at(&seed, totp::step_at(now) + 1)
}

/// **The lockout exists over HTTP**, which is the only place an attacker can reach it.
///
/// # The defect this is written against
///
/// `verify_code` counts a wrong code by writing `failed_attempts` into the caller's transaction.
/// The route returned that error through `?`, which drops the transaction un-committed — so
/// Postgres rolled the increment back and D97 §1.3's five-guess budget was, over HTTP, unbounded.
/// The store-level suite passed the whole time because it COMMITS after each attempt
/// (`crates/auth/tests/staff_2fa.rs`): it tested the mechanism the route did not perform, and
/// `/v1/staff/2fa/verify` had no test of any kind.
///
/// Unbounded guessing at p = 3/10^6 per request is roughly 333k expected attempts — under an hour
/// at 100 rps — and there is no rate limiter in front of it. It defeats exactly the compensation
/// D97 §1 adds to D12's passwordless design: mailbox, session, factor, every held scope.
///
/// # The controls, all in this run
///
///  - the RIGHT code is accepted on this very route, so the refusals below are not a route that
///    refuses everything;
///  - the count is read from the ROW, so a `429` produced by anything other than the budget would
///    not satisfy it;
///  - a second account guesses once and stays open, so the lock is per-account rather than a global
///    switch this test happened to trip.
#[tokio::test]
async fn wrong_codes_lock_the_factor_over_http_and_the_count_survives() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let granter = fresh_account(&mut conn, "lockgranter").await;
    let (victim, token) =
        ready_holder(&mut conn, "lockvictim", Scope::ModerationReview, &granter).await;

    // CONTROL 1.
    let good = next_code(&mut conn, &victim.id).await;
    let (status, body) = send(
        &state,
        request(
            "POST",
            "/v1/staff/2fa/verify",
            Some(&token),
            Some(&json!({ "code": good })),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the correct code is accepted on this route: {body}"
    );
    let (failed, _) = factor_counter(&mut conn, &victim.id).await;
    assert_eq!(failed, 0, "a success clears the budget");

    // A wrong code, exactly FAILURE_LIMIT times. Every one of these is a real HTTP request through
    // the assembled router, which is the whole point.
    let mut statuses = Vec::new();
    for attempt in 0..ever_now_auth::staff::FAILURE_LIMIT {
        let (status, _) = send(
            &state,
            request(
                "POST",
                "/v1/staff/2fa/verify",
                Some(&token),
                Some(&json!({ "code": format!("{:06}", 100_000 + attempt) })),
            ),
        )
        .await;
        statuses.push(status.as_u16());
    }

    // THE ASSERTION THE PRODUCT FAILED.
    let (failed, locked) = factor_counter(&mut conn, &victim.id).await;
    assert_eq!(
        failed,
        ever_now_auth::staff::FAILURE_LIMIT,
        "every wrong code over HTTP must be COUNTED — a rolled-back increment is no budget at all \
         (statuses: {statuses:?})"
    );
    assert!(
        locked.is_some(),
        "the factor must be LOCKED once the budget is spent (statuses: {statuses:?})"
    );

    // Enforced on the next request, not merely recorded.
    let (status, body) = send(
        &state,
        request(
            "POST",
            "/v1/staff/2fa/verify",
            Some(&token),
            Some(&json!({ "code": "000000" })),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::TOO_MANY_REQUESTS,
        "the budget is spent, so the route answers 429: {body}"
    );

    // CONTROL 3.
    let (bystander, other) = ready_holder(
        &mut conn,
        "lockbystander",
        Scope::ModerationReview,
        &granter,
    )
    .await;
    let (status, _) = send(
        &state,
        request(
            "POST",
            "/v1/staff/2fa/verify",
            Some(&other),
            Some(&json!({ "code": "111111" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (failed, locked) = factor_counter(&mut conn, &bystander.id).await;
    assert_eq!(failed, 1, "one guess counts as one");
    assert!(locked.is_none(), "one guess is not a lockout");
}

/// The same durability on the RECOVERY lane, which spends a different credential through a
/// different store call and had the identical rolled-back-transaction defect.
///
/// Ten codes with no budget is a list somebody can simply walk.
#[tokio::test]
async fn wrong_recovery_codes_are_counted_over_http() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let granter = fresh_account(&mut conn, "recbudgetgranter").await;
    let holder = fresh_account(&mut conn, "recbudget").await;
    grant(&mut conn, &holder, Scope::LedgerRead, &granter).await;
    let token = admin_session(&mut conn, &holder).await;

    // Enrolled through the routes, because the recovery codes are shown ONCE in that response and
    // stored hashed — there is deliberately nowhere else to read them from (D99 §1).
    let (status, body) = send(
        &state,
        request("POST", "/v1/staff/2fa/enrol", Some(&token), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "got: {body}");
    let codes: Vec<String> = serde_json::from_str::<Value>(&body).expect("json")["recovery_codes"]
        .as_array()
        .expect("codes")
        .iter()
        .map(|code| code.as_str().expect("string").to_owned())
        .collect();
    let seed = stored_seed(&mut conn, &holder.id).await;
    let code = totp::code_at(
        &seed,
        totp::step_at(u64::try_from(OffsetDateTime::now_utc().unix_timestamp()).unwrap()),
    );
    let (status, body) = send(
        &state,
        request(
            "POST",
            "/v1/staff/2fa/enrol/confirm",
            Some(&token),
            Some(&json!({ "code": code, "codes_acknowledged": true })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "got: {body}");

    for attempt in 0..3 {
        let (status, _) = send(
            &state,
            request(
                "POST",
                "/v1/staff/2fa/recover",
                Some(&token),
                Some(&json!({ "code": format!("NOPENOPE-NOPENOPE-NOPENOPE-{attempt:04}") })),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    let (failed, _) = factor_counter(&mut conn, &holder.id).await;
    assert_eq!(
        failed, 3,
        "a wrong recovery code spends budget too, or the ten codes can be walked at leisure"
    );

    // THE CONTROL: a real code from the same set still works, so the counting above is not a route
    // that refuses every recovery attempt.
    let (status, body) = send(
        &state,
        request(
            "POST",
            "/v1/staff/2fa/recover",
            Some(&token),
            Some(&json!({ "code": codes[0] })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "got: {body}");
}

/// A wrong code at ENROLMENT confirmation is counted too.
///
/// The third lane with the same shape, and the one that matters most in the enrolment window D97 §1
/// opens: a grant is inert until a factor is confirmed, so this is the route an attacker who has
/// reached a bootstrapped account has to get past.
#[tokio::test]
async fn a_wrong_enrolment_code_is_counted_over_http() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let granter = fresh_account(&mut conn, "enrolbudgetgranter").await;
    let holder = fresh_account(&mut conn, "enrolbudget").await;
    grant(&mut conn, &holder, Scope::LedgerRead, &granter).await;
    let token = admin_session(&mut conn, &holder).await;

    let (status, body) = send(
        &state,
        request("POST", "/v1/staff/2fa/enrol", Some(&token), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "got: {body}");

    let (status, _) = send(
        &state,
        request(
            "POST",
            "/v1/staff/2fa/enrol/confirm",
            Some(&token),
            Some(&json!({ "code": "123456", "codes_acknowledged": true })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (failed, _) = factor_counter(&mut conn, &holder.id).await;
    assert_eq!(failed, 1, "a wrong confirmation code spends budget");

    // The control: the right code still completes the enrolment, so the count above is not a route
    // that refuses every confirmation.
    let seed = stored_seed(&mut conn, &holder.id).await;
    let code = totp::code_at(
        &seed,
        totp::step_at(u64::try_from(OffsetDateTime::now_utc().unix_timestamp()).unwrap()),
    );
    let (status, body) = send(
        &state,
        request(
            "POST",
            "/v1/staff/2fa/enrol/confirm",
            Some(&token),
            Some(&json!({ "code": code, "codes_acknowledged": true })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "got: {body}");
    let (failed, _) = factor_counter(&mut conn, &holder.id).await;
    assert_eq!(failed, 0, "a success clears the budget");
}

// ── what a staff recovery ends ─────────────────────────────────────────────────────────────────

/// Enrols and confirms a factor through the staff routes, and hands back the seed and the ten
/// recovery codes the holder was shown.
async fn enrolled_over_http(
    state: &AppState,
    conn: &mut PgConnection,
    holder: &Account,
    token: &str,
) -> (Vec<u8>, Vec<String>) {
    let (status, body) = send(
        state,
        request("POST", "/v1/staff/2fa/enrol", Some(token), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "got: {body}");
    let codes: Vec<String> = serde_json::from_str::<Value>(&body).expect("json")["recovery_codes"]
        .as_array()
        .expect("codes")
        .iter()
        .map(|code| code.as_str().expect("string").to_owned())
        .collect();
    let seed = stored_seed(conn, &holder.id).await;
    let code = totp::code_at(
        &seed,
        totp::step_at(u64::try_from(OffsetDateTime::now_utc().unix_timestamp()).unwrap()),
    );
    let (status, body) = send(
        state,
        request(
            "POST",
            "/v1/staff/2fa/enrol/confirm",
            Some(token),
            Some(&json!({ "code": code, "codes_acknowledged": true })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "got: {body}");
    (seed, codes)
}

/// **A staff recovery ends the lost factor for whoever holds it.**
///
/// "Lost" includes "in somebody else's hands". The staff route runs the function the public
/// site's route runs (`ever_now_auth::staff::recover_factor`), and this holds it to the same four
/// things over HTTP: the holder's other sessions are signed out, a code that is correct for the
/// lost authenticator cannot confirm it back into service, a second code finds nothing to recover
/// and is not spent, and the holder's address is mailed once with no code in the mail.
///
/// A recovery that cleared `enrolled_at` and kept the seed would let a second admin session
/// holding the lost phone confirm the old factor back on with one request.
#[tokio::test]
async fn a_staff_recovery_ends_the_lost_factor_for_whoever_holds_it() {
    let Some((state, pool)) = staff_state().await else {
        return;
    };
    let mut conn = pool.acquire().await.expect("connection");
    let granter = fresh_account(&mut conn, "recendsgranter").await;
    let holder = fresh_account(&mut conn, "recends").await;
    grant(&mut conn, &holder, Scope::LedgerRead, &granter).await;
    let token = admin_session(&mut conn, &holder).await;
    let (seed, codes) = enrolled_over_http(&state, &mut conn, &holder, &token).await;

    // THE CONTROL: a second admin session of the same holder is live before the recovery.
    let other = admin_session(&mut conn, &holder).await;
    let (status, body) = send(&state, request("GET", "/v1/staff/me", Some(&other), None)).await;
    assert_eq!(status, StatusCode::OK, "got: {body}");

    let recover = |code: &str| {
        request(
            "POST",
            "/v1/staff/2fa/recover",
            Some(&token),
            Some(&json!({ "code": code })),
        )
    };
    let (status, body) = send(&state, recover(&codes[0])).await;
    assert_eq!(status, StatusCode::OK, "got: {body}");

    // Every OTHER session of the holder is signed out; the one that recovered stays.
    let (status, body) = send(&state, request("GET", "/v1/staff/me", Some(&other), None)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "got: {body}");
    let (status, body) = send(&state, request("GET", "/v1/staff/me", Some(&token), None)).await;
    assert_eq!(status, StatusCode::OK, "got: {body}");

    // A code that is CORRECT for the lost authenticator cannot confirm it back into service. The
    // next step's code, which no enrolment has spent: on a seed that was not retired it would be
    // accepted (`next_code`), so the retired seed is the only thing that can refuse it.
    let old_code = totp::code_at(
        &seed,
        totp::step_at(u64::try_from(OffsetDateTime::now_utc().unix_timestamp()).unwrap()) + 1,
    );
    let (status, body) = send(
        &state,
        request(
            "POST",
            "/v1/staff/2fa/enrol/confirm",
            Some(&token),
            Some(&json!({ "code": old_code, "codes_acknowledged": true })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "got: {body}");
    assert!(
        body.contains("turned off with a recovery code"),
        "got: {body}"
    );
    let (_, body) = send(&state, request("GET", "/v1/staff/me", Some(&token), None)).await;
    assert!(body.contains("\"enrolled\":false"), "got: {body}");

    // A second code of the set finds nothing to recover, and is not spent by the attempt.
    let (status, body) = send(&state, recover(&codes[1])).await;
    assert_eq!(status, StatusCode::CONFLICT, "got: {body}");
    let spent: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM account_recovery_code WHERE account_id = $1 AND used_at IS NOT NULL",
    )
    .bind(&holder.id)
    .fetch_one(&mut *conn)
    .await
    .expect("count");
    assert_eq!(spent, 1, "one code was spent, and only one");

    // The holder's address is told, once, and the mail carries no code.
    let mails: Vec<String> = sqlx::query_scalar(
        "SELECT body FROM mail_outbox WHERE to_email = $1 AND subject LIKE '%second factor%'",
    )
    .bind(holder.email.as_deref().expect("an address"))
    .fetch_all(&mut *conn)
    .await
    .expect("mails");
    assert_eq!(mails.len(), 1, "one mail for one recovery, got {mails:?}");
    assert!(
        codes.iter().all(|code| !mails[0].contains(code.as_str())),
        "a mail must not carry a recovery code"
    );
}
