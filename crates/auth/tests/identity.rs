// SPDX-License-Identifier: Apache-2.0
//! The identity lifecycle against real Postgres: magic link → account → session → handle.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use ever_now_auth::{
    LOGIN_ISSUE_LIMIT, LOGIN_ISSUE_WINDOW, claim_handle, create_session, issue_login,
    revoke_session, session_account, verify_login,
};
use ever_now_db::{PgPool, apply as apply_migrations, connect, core_migration_set};
use sqlx::{Acquire as _, Row as _};
use time::{Duration, OffsetDateTime};

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — identity is a security path"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 8).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    Some(pool)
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
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{label}-{nanos}-{seq}@example.test")
}

async fn login_fresh(conn: &mut sqlx::PgConnection, label: &str) -> ever_now_auth::Account {
    let email = unique_email(label);
    let now = OffsetDateTime::now_utc();
    let mut tx = conn.begin().await.expect("begin");
    let issued = issue_login(&mut tx, &email, "http://web.test/v", now)
        .await
        .expect("issue");
    let account = verify_login(&mut tx, &issued.raw, now)
        .await
        .expect("verify");
    tx.commit().await.expect("commit");
    account
}

/// The whole happy path, plus the properties that make it safe: the raw token is never stored,
/// the link is single-use, and the mail rides the same transaction.
#[tokio::test]
async fn magic_link_login_end_to_end() {
    let Some(pool) = pool().await else { return };
    let email = unique_email("login");
    let now = OffsetDateTime::now_utc();

    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let issued = issue_login(&mut tx, &email, "http://web.test/login/verify", now)
        .await
        .expect("issue");
    tx.commit().await.expect("commit");

    // The raw token appears in the OUTBOX MAIL and nowhere else in the database.
    let stored: i64 =
        sqlx::query("SELECT COUNT(*)::bigint AS n FROM login_token WHERE token_hash = $1")
            .bind(&issued.raw)
            .fetch_one(&mut *conn)
            .await
            .expect("query")
            .try_get("n")
            .expect("n");
    assert_eq!(
        stored, 0,
        "the raw token must never be stored — only its hash"
    );
    let mail: String =
        sqlx::query("SELECT body FROM mail_outbox WHERE to_email = $1 ORDER BY id DESC LIMIT 1")
            .bind(&email)
            .fetch_one(&mut *conn)
            .await
            .expect("mail row exists — it rode the login transaction")
            .try_get("body")
            .expect("body");
    assert!(mail.contains(&issued.raw), "the mail carries the link");

    // Verify once: an account exists now.
    let mut tx = conn.begin().await.expect("begin");
    let account = verify_login(&mut tx, &issued.raw, now)
        .await
        .expect("verify");
    tx.commit().await.expect("commit");
    assert_eq!(account.email.as_deref(), Some(email.as_str()));
    assert!(account.handle.is_none(), "no handle until one is claimed");

    // Verify twice: single-use, and the failure is indistinguishable from expiry.
    let mut tx = conn.begin().await.expect("begin");
    let replay = verify_login(&mut tx, &issued.raw, now).await;
    assert!(replay.is_err(), "a consumed link must not work again");
    drop(tx);

    // Session lifecycle.
    let mut tx = conn.begin().await.expect("begin");
    let session = create_session(&mut tx, &account.id, now)
        .await
        .expect("session");
    tx.commit().await.expect("commit");
    let live = session_account(&mut conn, &session.raw, now)
        .await
        .expect("lookup")
        .expect("live session resolves");
    assert_eq!(live.id, account.id);
    assert!(
        session_account(&mut conn, &session.raw, now + Duration::days(31))
            .await
            .expect("lookup")
            .is_none(),
        "an expired session answers exactly like an unknown one"
    );
    revoke_session(&mut conn, &session.raw)
        .await
        .expect("revoke");
    assert!(
        session_account(&mut conn, &session.raw, now)
            .await
            .expect("lookup")
            .is_none(),
        "a revoked session answers exactly like an unknown one"
    );
}

/// An expired link never logs in, even untouched.
#[tokio::test]
async fn an_expired_link_is_dead() {
    let Some(pool) = pool().await else { return };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let issued = issue_login(&mut tx, &unique_email("expiry"), "http://web.test/v", now)
        .await
        .expect("issue");
    tx.commit().await.expect("commit");

    let mut tx = conn.begin().await.expect("begin");
    let late = verify_login(&mut tx, &issued.raw, now + Duration::minutes(16)).await;
    assert!(late.is_err(), "15 minutes means 15 minutes");
}

/// The handle regime at the API's enforcement point: reserved names refused, uniqueness is the
/// constraint's job, and an account cannot rotate its identity.
#[tokio::test]
async fn handle_claims_hold_the_namespace_regime() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let first = login_fresh(&mut conn, "handle-a").await;
    let second = login_fresh(&mut conn, "handle-b").await;

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let handle = format!("seller-{}", nanos % 1_000_000_000);

    let mut tx = conn.begin().await.expect("begin");
    claim_handle(&mut tx, &first.id, &handle)
        .await
        .expect("first claim");
    claim_handle(&mut tx, &first.id, &handle)
        .await
        .expect("re-claiming your own handle is idempotent");
    tx.commit().await.expect("commit");

    let mut tx = conn.begin().await.expect("begin");
    assert!(
        claim_handle(&mut tx, &second.id, &handle).await.is_err(),
        "a taken handle is refused"
    );
    drop(tx);
    let mut tx = conn.begin().await.expect("begin");
    assert!(
        claim_handle(&mut tx, &first.id, "different-name")
            .await
            .is_err(),
        "an account cannot rotate to a second handle"
    );
    drop(tx);
    let mut tx = conn.begin().await.expect("begin");
    assert!(
        claim_handle(&mut tx, &second.id, "dashboard")
            .await
            .is_err(),
        "reserved names are pages, never sellers"
    );
    drop(tx);

    // D84 category 2: the brand and its authority terms are reserved handles too — `evernow` was
    // claimable before this wall existed.
    let mut tx = conn.begin().await.expect("begin");
    assert!(
        claim_handle(&mut tx, &second.id, "evernow").await.is_err(),
        "the brand is a page, never a seller (D84 category 2)"
    );
    drop(tx);

    // D97 §4 at the booking write point: a confusable of a TAKEN handle is refused here too, not
    // only at the checkout intent — the two checks are apart in time. `first` holds `seller-<n>`;
    // `se1ler-<n>` (a digit `1` for the `l`) folds to the same skeleton.
    let confusable = handle.replacen("seller-", "se1ler-", 1);
    let mut tx = conn.begin().await.expect("begin");
    assert!(
        claim_handle(&mut tx, &second.id, &confusable)
            .await
            .is_err(),
        "a confusable of a taken handle is refused at booking"
    );
    drop(tx);

    // The control: a genuinely distinct, unreserved, non-confusable handle DOES claim — so the
    // walls above refuse near-misses, not every name. Done last, since it makes `second` a seller.
    let distinct = format!("wren-barlow-{}", nanos % 1_000_000_000);
    let mut tx = conn.begin().await.expect("begin");
    claim_handle(&mut tx, &second.id, &distinct)
        .await
        .expect("a distinct, unreserved, non-confusable handle claims");
    tx.commit().await.expect("commit");
}

/// A magic link is a mail somebody else's inbox receives, so issuing them is rate limited.
///
/// The address in the request is not the caller's to prove. Anyone can post any e-mail to
/// `/v1/auth/login`, which means anyone can make Ever Now mail a stranger — repeatedly, as fast as the
/// endpoint answers, from an unauthenticated request. That is the endpoint being used as a mailer
/// against a person who never signed up, and the cost lands on our sending reputation as well as on
/// them.
///
/// The limit is per ADDRESS and deliberately not per account: an address with no account is exactly
/// the one worth protecting, since it belongs to someone who has no relationship with us at all.
#[tokio::test]
async fn issuing_magic_links_to_one_address_is_rate_limited() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let victim = unique_email("flooded");
    let bystander = unique_email("bystander");
    let now = OffsetDateTime::now_utc();

    // The allowance is spent honestly, one link at a time, as a person retrying would.
    for attempt in 1..=LOGIN_ISSUE_LIMIT {
        let mut tx = conn.begin().await.expect("begin");
        issue_login(&mut tx, &victim, "https://ever.test/login/verify", now)
            .await
            .unwrap_or_else(|error| {
                panic!("link {attempt} of {LOGIN_ISSUE_LIMIT} must be allowed: {error}")
            });
        tx.commit().await.expect("commit");
    }

    // One more, and it is refused.
    let mut tx = conn.begin().await.expect("begin");
    let refused = issue_login(&mut tx, &victim, "https://ever.test/login/verify", now).await;
    tx.rollback().await.expect("rollback");
    assert!(
        matches!(refused, Err(ever_now_core::EverNowError::TooMany(_))),
        "the link past the allowance must be refused as too many, not sent: {refused:?}"
    );

    // ── Control: the limit is per address ───────────────────────────────────────────────────────
    // A global limit would pass the assertion above while letting one attacker lock every person on
    // the platform out of signing in, which is a worse bug than the one being fixed.
    let mut tx = conn.begin().await.expect("begin");
    issue_login(&mut tx, &bystander, "https://ever.test/login/verify", now)
        .await
        .expect("a different address is unaffected by the flooded one");
    tx.commit().await.expect("commit");

    // ── Control: the refusal wrote nothing ──────────────────────────────────────────────────────
    // A refusal that still queued the mail would be a limit in name only.
    let mailed: i64 =
        sqlx::query("SELECT count(*)::bigint AS n FROM mail_outbox WHERE to_email = $1")
            .bind(&victim)
            .fetch_one(&mut *conn)
            .await
            .expect("count")
            .try_get("n")
            .expect("column");
    assert_eq!(
        mailed,
        i64::from(LOGIN_ISSUE_LIMIT),
        "exactly the allowed links were mailed — no more, and none lost"
    );
}

/// The window moves: an address refused now can sign in later.
///
/// Without this the limit could be implemented as "ever", which would permanently lock out anyone
/// who clicked the button too often on their first day. The test asserts on the window rather than
/// sleeping through it — `issue_login` takes `now`, so the clock is an argument, not a wait.
#[tokio::test]
async fn the_rate_limit_window_expires() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let email = unique_email("patient");
    let now = OffsetDateTime::now_utc();

    for _ in 0..LOGIN_ISSUE_LIMIT {
        let mut tx = conn.begin().await.expect("begin");
        issue_login(&mut tx, &email, "https://ever.test/login/verify", now)
            .await
            .expect("within the allowance");
        tx.commit().await.expect("commit");
    }

    // Control: still refused at the same instant, or the assertion below proves nothing.
    let mut tx = conn.begin().await.expect("begin");
    let now_refused = issue_login(&mut tx, &email, "https://ever.test/login/verify", now).await;
    tx.rollback().await.expect("rollback");
    assert!(
        matches!(now_refused, Err(ever_now_core::EverNowError::TooMany(_))),
        "refused while the window holds: {now_refused:?}"
    );

    let mut tx = conn.begin().await.expect("begin");
    issue_login(
        &mut tx,
        &email,
        "https://ever.test/login/verify",
        now + LOGIN_ISSUE_WINDOW + Duration::seconds(1),
    )
    .await
    .expect("once the window has passed the same address may ask again");
    tx.commit().await.expect("commit");
}
