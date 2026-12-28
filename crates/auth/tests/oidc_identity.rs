// SPDX-License-Identifier: Apache-2.0
//! Sign-in through an issuer against real Postgres (spec 044): the attempt is single-use, short and
//! bound to its provider, and a subject reaches exactly the account its verified address proved.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use ever_now_auth::{
    ExternalIdentity, IdentityRefusal, OIDC_LOGIN_TTL, begin_oidc_login, consume_oidc_login,
    create_session, issue_login, session_account, sign_in_with_identity, verify_login,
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

/// Distinct across runs (the clock) and within one (the counter, as a separate field — see
/// `identity.rs` for why a sum of the two is not unique).
fn unique(label: &str) -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{label}-{nanos}-{seq}")
}

fn identity<'a>(subject: &'a str, email: Option<&'a str>, verified: bool) -> ExternalIdentity<'a> {
    ExternalIdentity {
        provider: "ever_id",
        subject,
        email,
        email_verified: verified,
    }
}

#[tokio::test]
async fn an_attempt_is_spent_once_within_its_ttl_and_only_by_its_provider() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.unwrap();
    let now = OffsetDateTime::now_utc();

    let attempt = begin_oidc_login(&mut conn, "ever_id", now).await.unwrap();
    assert_eq!(attempt.state.len(), 64);
    assert_eq!(attempt.binding.len(), 64);
    assert_eq!(attempt.code_verifier.len(), 64);
    assert_ne!(attempt.state, attempt.code_verifier);
    assert_ne!(attempt.state, attempt.binding);
    assert_eq!(attempt.expires_at, now + OIDC_LOGIN_TTL);

    // The raw state is never stored.
    let stored: i64 =
        sqlx::query("SELECT count(*)::bigint AS n FROM oidc_login WHERE state_hash = $1")
            .bind(&attempt.state)
            .fetch_one(&mut *conn)
            .await
            .unwrap()
            .get("n");
    assert_eq!(stored, 0, "the state is stored only as its hash");

    // Another provider's callback cannot spend it — and trying does not burn it.
    assert_eq!(
        consume_oidc_login(&mut conn, "rauthy", &attempt.state, &attempt.binding, now)
            .await
            .unwrap(),
        None
    );
    // Nor can the callback URL alone: the state without the starting browser's binding.
    for wrong in ["", attempt.state.as_str(), "f".repeat(64).as_str()] {
        assert_eq!(
            consume_oidc_login(&mut conn, "ever_id", &attempt.state, wrong, now)
                .await
                .unwrap(),
            None,
            "a leaked callback URL redeems nothing"
        );
    }
    let verifier = consume_oidc_login(&mut conn, "ever_id", &attempt.state, &attempt.binding, now)
        .await
        .unwrap();
    assert_eq!(verifier.as_deref(), Some(attempt.code_verifier.as_str()));
    assert_eq!(
        consume_oidc_login(&mut conn, "ever_id", &attempt.state, &attempt.binding, now)
            .await
            .unwrap(),
        None,
        "single use"
    );

    let late = begin_oidc_login(&mut conn, "ever_id", now).await.unwrap();
    assert_eq!(
        consume_oidc_login(
            &mut conn,
            "ever_id",
            &late.state,
            &late.binding,
            now + OIDC_LOGIN_TTL
        )
        .await
        .unwrap(),
        None,
        "expired at its TTL"
    );
    assert_eq!(
        consume_oidc_login(&mut conn, "ever_id", "not-a-state", &late.binding, now)
            .await
            .unwrap(),
        None
    );
    assert!(begin_oidc_login(&mut conn, "Ever-ID", now).await.is_err());
}

#[tokio::test]
async fn racing_callbacks_spend_an_attempt_exactly_once() {
    let Some(pool) = pool().await else { return };
    let now = OffsetDateTime::now_utc();
    let attempt = {
        let mut conn = pool.acquire().await.unwrap();
        begin_oidc_login(&mut conn, "ever_id", now).await.unwrap()
    };
    let mut handles = Vec::new();
    for _ in 0..8 {
        let pool = pool.clone();
        let state = attempt.state.clone();
        let binding = attempt.binding.clone();
        handles.push(tokio::spawn(async move {
            let mut conn = pool.acquire().await.unwrap();
            consume_oidc_login(&mut conn, "ever_id", &state, &binding, now)
                .await
                .unwrap()
        }));
    }
    let mut spent = 0;
    for handle in handles {
        if handle.await.unwrap().is_some() {
            spent += 1;
        }
    }
    assert_eq!(spent, 1);
}

#[tokio::test]
async fn a_verified_address_creates_the_account_and_the_subject_keeps_it() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.unwrap();
    let now = OffsetDateTime::now_utc();
    let subject = unique("sub");
    let email = format!("{}@example.test", unique("first"));

    let mut tx = conn.begin().await.unwrap();
    let account = sign_in_with_identity(
        &mut tx,
        identity(&subject, Some(&email.to_uppercase()), true),
        now,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        account.email.as_deref(),
        Some(email.as_str()),
        "normalised like every path"
    );
    let session = create_session(&mut tx, &account.id, now).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        session_account(&mut conn, &session.raw, now)
            .await
            .unwrap()
            .map(|a| a.id),
        Some(account.id.clone())
    );

    // The issuer now states another address (or none, unverified): the subject still leads home.
    let moved = format!("{}@example.test", unique("moved"));
    let again = sign_in_with_identity(&mut conn, identity(&subject, Some(&moved), false), now)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(again.id, account.id);
    assert_eq!(
        again.email.as_deref(),
        Some(email.as_str()),
        "the mailbox is not rewritten"
    );
    let again = sign_in_with_identity(&mut conn, identity(&subject, None, false), now)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(again.id, account.id);
}

#[tokio::test]
async fn a_magic_link_account_is_never_taken_by_a_new_subject() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.unwrap();
    let now = OffsetDateTime::now_utc();
    let email = format!("{}@example.test", unique("magic"));

    let mut tx = conn.begin().await.unwrap();
    let issued = issue_login(&mut tx, &email, "http://web.test/v", now)
        .await
        .unwrap();
    let by_link = verify_login(&mut tx, &issued.raw, now).await.unwrap();
    tx.commit().await.unwrap();

    // "Verified" is the issuer's word, which any tenant owner there can give for any address.
    let subject = unique("sub");
    let refused = sign_in_with_identity(&mut conn, identity(&subject, Some(&email), true), now)
        .await
        .unwrap();
    assert_eq!(refused, Err(IdentityRefusal::AddressInUse));
    let bound: i64 = sqlx::query(
        "SELECT count(*)::bigint AS n FROM account_identity WHERE account_id = $1 OR subject = $2",
    )
    .bind(&by_link.id)
    .bind(&subject)
    .fetch_one(&mut *conn)
    .await
    .unwrap()
    .get("n");
    assert_eq!(bound, 0, "a refusal binds nothing");
}

#[tokio::test]
async fn an_account_ever_id_created_still_opens_with_the_magic_link() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.unwrap();
    let now = OffsetDateTime::now_utc();
    let email = format!("{}@example.test", unique("both"));

    let by_issuer =
        sign_in_with_identity(&mut conn, identity(&unique("sub"), Some(&email), true), now)
            .await
            .unwrap()
            .unwrap();
    let mut tx = conn.begin().await.unwrap();
    let issued = issue_login(&mut tx, &email, "http://web.test/v", now)
        .await
        .unwrap();
    let by_link = verify_login(&mut tx, &issued.raw, now).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        by_link.id, by_issuer.id,
        "the mailbox is proof enough: one person, one account"
    );
}

#[tokio::test]
async fn an_unverified_address_signs_nobody_in() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.unwrap();
    let now = OffsetDateTime::now_utc();
    let email = format!("{}@example.test", unique("victim"));
    let (victim, _) = {
        let mut tx = conn.begin().await.unwrap();
        let made = ever_now_auth::find_or_create_account(&mut tx, &email)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        made
    };

    let subject = unique("attacker");
    let refused = sign_in_with_identity(&mut conn, identity(&subject, Some(&email), false), now)
        .await
        .unwrap();
    assert_eq!(refused, Err(IdentityRefusal::UnverifiedEmail));
    let refused = sign_in_with_identity(&mut conn, identity(&subject, None, true), now)
        .await
        .unwrap();
    assert_eq!(refused, Err(IdentityRefusal::UnverifiedEmail));

    let bound: i64 = sqlx::query(
        "SELECT count(*)::bigint AS n FROM account_identity WHERE account_id = $1 OR subject = $2",
    )
    .bind(&victim.id)
    .bind(&subject)
    .fetch_one(&mut *conn)
    .await
    .unwrap()
    .get("n");
    assert_eq!(bound, 0, "a refusal binds nothing");
}

#[tokio::test]
async fn an_existing_account_refuses_every_new_subject_and_keeps_its_own() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.unwrap();
    let now = OffsetDateTime::now_utc();
    let email = format!("{}@example.test", unique("owner"));
    let first = unique("sub-a");
    let second = unique("sub-b");

    let account = sign_in_with_identity(&mut conn, identity(&first, Some(&email), true), now)
        .await
        .unwrap()
        .unwrap();
    let refused = sign_in_with_identity(&mut conn, identity(&second, Some(&email), true), now)
        .await
        .unwrap();
    assert_eq!(refused, Err(IdentityRefusal::AddressInUse));

    // Control: the first subject still signs in, so the refusal is about the second, not a break.
    let still = sign_in_with_identity(&mut conn, identity(&first, Some(&email), true), now)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(still.id, account.id);

    // Another provider's subject is a new subject too: it does not reach the account by address.
    let other = sign_in_with_identity(
        &mut conn,
        ExternalIdentity {
            provider: "rauthy",
            subject: &second,
            email: Some(&email),
            email_verified: true,
        },
        now,
    )
    .await
    .unwrap();
    assert_eq!(other, Err(IdentityRefusal::AddressInUse));
}

#[tokio::test]
async fn the_sweep_removes_attempts_a_day_past_expiry_and_keeps_the_rest() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.unwrap();
    let long_ago = OffsetDateTime::now_utc() - Duration::days(3);
    let old = begin_oidc_login(&mut conn, "ever_id", long_ago)
        .await
        .unwrap();
    let recent = begin_oidc_login(
        &mut conn,
        "ever_id",
        OffsetDateTime::now_utc() - Duration::hours(2),
    )
    .await
    .unwrap();
    // Any new attempt runs the sweep.
    begin_oidc_login(&mut conn, "ever_id", OffsetDateTime::now_utc())
        .await
        .unwrap();
    let present = |state: String| {
        let pool = pool.clone();
        async move {
            let mut conn = pool.acquire().await.unwrap();
            let n: i64 = sqlx::query(
                "SELECT count(*)::bigint AS n FROM oidc_login WHERE state_hash = encode(sha256($1::bytea), 'hex')",
            )
            .bind(state.as_bytes())
            .fetch_one(&mut *conn)
            .await
            .unwrap()
            .get("n");
            n
        }
    };
    assert_eq!(present(old.state).await, 0, "swept");
    assert_eq!(
        present(recent.state).await,
        1,
        "kept: expired less than a day ago"
    );
}
