// SPDX-License-Identifier: Apache-2.0
//! The staff second factor against real Postgres (D97, D99).
//!
//! Every rule in this file is one an attacker gets to test in production, so every assertion here
//! carries a control: the refusal is paired with the same operation succeeding under the condition
//! that is supposed to admit it. A test that only asserts "this is refused" passes just as happily
//! against an implementation that refuses everything, which is the way a security suite ends up
//! proving nothing.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use ever_now_auth::{
    Account, SeedKey,
    staff::{
        AUDIENCE_ADMIN, FAILURE_LIMIT, STAFF_SESSION_TTL, begin_enrolment,
        clear_factor_verification, confirm_enrolment, consume_recovery_code, create_admin_session,
        factor_state, mark_session_verified, session_context, verify_code,
    },
    totp,
};
use ever_now_core::EverNowError;
use ever_now_db::{PgPool, apply as apply_migrations, connect, core_migration_set};
use sqlx::{Acquire as _, PgConnection, Row as _};
use time::{Duration, OffsetDateTime};

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the second factor is a security path"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 6).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    Some(pool)
}

/// A fixed key: these tests are about the state machine, and a random key per run would make a
/// failure impossible to reproduce from the test name alone.
fn key() -> SeedKey {
    use base64::Engine as _;
    SeedKey::from_base64(&base64::engine::general_purpose::STANDARD.encode([17_u8; 32]))
        .expect("a 32-byte key")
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

/// An account, straight through the real login path so nothing here depends on a fixture the
/// product does not use.
async fn fresh_account(conn: &mut PgConnection, label: &str) -> Account {
    let email = unique_email(label);
    let now = OffsetDateTime::now_utc();
    let mut tx = conn.begin().await.expect("begin");
    let issued = ever_now_auth::issue_login(&mut tx, &email, "http://admin.test/login/verify", now)
        .await
        .expect("issue");
    let account = ever_now_auth::verify_login(&mut tx, &issued.raw, now)
        .await
        .expect("verify");
    tx.commit().await.expect("commit");
    account
}

/// Reads the seed back the way the server does: decrypt the stored row with the key and the
/// account id as AAD. Nothing test-only is added to the crate for this, and doing it this way also
/// proves the round trip works against a real `BYTEA` column rather than in memory.
async fn seed_of(conn: &mut PgConnection, key: &SeedKey, account_id: &str) -> Vec<u8> {
    let row =
        sqlx::query("SELECT secret_cipher, secret_nonce FROM account_totp WHERE account_id = $1")
            .bind(account_id)
            .fetch_one(&mut *conn)
            .await
            .expect("a stored factor");
    let cipher: Vec<u8> = row.try_get("secret_cipher").expect("cipher");
    let nonce: Vec<u8> = row.try_get("secret_nonce").expect("nonce");
    key.open(account_id, &cipher, &nonce).expect("open")
}

/// Begins a replacement of `account`'s live factor from a session that presented it, and returns
/// the waiting seed and its recovery codes.
async fn replacement(
    conn: &mut PgConnection,
    key: &SeedKey,
    account: &Account,
) -> (Vec<u8>, Vec<String>) {
    let mut tx = conn.begin().await.expect("begin");
    let begun = begin_enrolment(
        &mut tx,
        key,
        account,
        "Ever Now test",
        true,
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("a replacement from a session that presented the factor");
    tx.commit().await.expect("commit");
    let (cipher, nonce): (Vec<u8>, Vec<u8>) = sqlx::query_as(
        "SELECT pending_cipher, pending_nonce FROM account_totp WHERE account_id = $1",
    )
    .bind(&account.id)
    .fetch_one(&mut *conn)
    .await
    .expect("a waiting replacement");
    let seed = key.open(&account.id, &cipher, &nonce).expect("open");
    (seed, begun.recovery_codes)
}

fn code_at(seed: &[u8], at: OffsetDateTime) -> String {
    totp::code_at(
        seed,
        totp::step_at(u64::try_from(at.unix_timestamp()).unwrap()),
    )
}

/// Enrols and confirms, returning the seed and the raw recovery codes.
async fn enrolled(
    conn: &mut PgConnection,
    key: &SeedKey,
    account: &Account,
) -> (Vec<u8>, Vec<String>) {
    let now = OffsetDateTime::now_utc();
    let mut tx = conn.begin().await.expect("begin");
    let enrolment = begin_enrolment(&mut tx, key, account, "Ever Now test", false, now)
        .await
        .expect("enrol");
    tx.commit().await.expect("commit");

    let seed = seed_of(&mut *conn, key, &account.id).await;
    let mut tx = conn.begin().await.expect("begin");
    confirm_enrolment(&mut tx, key, &account.id, &code_at(&seed, now), true, now)
        .await
        .expect("confirm");
    tx.commit().await.expect("commit");
    (seed, enrolment.recovery_codes)
}

/// D97 §1's enrol-before-effect, at the level the flag is written: the seed exists after step one
/// and the factor is still NOT enrolled. Only the confirm step — which needs a live code AND the
/// acknowledgement — flips it.
#[tokio::test]
async fn a_factor_is_not_enrolled_until_a_live_code_confirms_it() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let account = fresh_account(&mut conn, "enrol").await;
    let key = key();
    let now = OffsetDateTime::now_utc();

    let mut tx = conn.begin().await.expect("begin");
    let enrolment = begin_enrolment(&mut tx, &key, &account, "Ever Now test", false, now)
        .await
        .expect("enrol");
    tx.commit().await.expect("commit");

    assert_eq!(
        enrolment.recovery_codes.len(),
        totp::RECOVERY_CODE_COUNT,
        "D99 §1 mints a full set at enrolment"
    );
    let state = factor_state(&mut conn, &account.id)
        .await
        .expect("state")
        .expect("a pending factor");
    assert!(
        !state.is_enrolled(),
        "a seed that nobody has proven receipt of must not make a grant effective"
    );

    // Acknowledgement is required (D99 §1: the failure this prevents must not just move to
    // enrolment time).
    let seed = seed_of(&mut conn, &key, &account.id).await;
    let mut tx = conn.begin().await.expect("begin");
    let refused =
        confirm_enrolment(&mut tx, &key, &account.id, &code_at(&seed, now), false, now).await;
    tx.rollback().await.expect("rollback");
    assert!(
        matches!(refused, Err(EverNowError::Invalid(_))),
        "confirming without acknowledging the codes must fail, got {refused:?}"
    );

    // The control: the same code, acknowledged, completes enrolment.
    let mut tx = conn.begin().await.expect("begin");
    confirm_enrolment(&mut tx, &key, &account.id, &code_at(&seed, now), true, now)
        .await
        .expect("confirm");
    tx.commit().await.expect("commit");
    assert!(
        factor_state(&mut conn, &account.id)
            .await
            .expect("state")
            .expect("a factor")
            .is_enrolled(),
        "the acknowledged confirmation is what makes a grant effective"
    );
}

/// A code is accepted at most once. Without this the ±1-step skew window is a 90-second replay
/// window for anyone who watched the person type.
#[tokio::test]
async fn a_code_is_accepted_once_and_never_again() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let account = fresh_account(&mut conn, "replay").await;
    let key = key();
    let (seed, _codes) = enrolled(&mut conn, &key, &account).await;

    // Enrolment already consumed the current step's code, so start one step ahead: this test is
    // about a SECOND use, not about the confirm step.
    let later = OffsetDateTime::now_utc() + Duration::seconds(30);
    let code = code_at(&seed, later);

    let mut tx = conn.begin().await.expect("begin");
    verify_code(&mut tx, &key, &account.id, &code, later)
        .await
        .expect("the first use of a live code must work");
    tx.commit().await.expect("commit");

    let mut tx = conn.begin().await.expect("begin");
    let replay = verify_code(&mut tx, &key, &account.id, &code, later).await;
    tx.commit().await.expect("commit");
    assert!(
        matches!(replay, Err(EverNowError::Invalid(_))),
        "the same code must not be accepted twice, got {replay:?}"
    );

    // The control: an acceptor that refused everything would pass the assertion above. The NEXT
    // step's code is still accepted.
    let next = later + Duration::seconds(30);
    let mut tx = conn.begin().await.expect("begin");
    verify_code(&mut tx, &key, &account.id, &code_at(&seed, next), next)
        .await
        .expect("a later step's code must still work");
    tx.commit().await.expect("commit");
}

/// The replay defence has to be atomic, and this is the shape that breaks a read-then-write: two
/// requests carrying the same intercepted code, at the same instant.
#[tokio::test]
async fn two_racing_uses_of_one_code_accept_exactly_one() {
    let Some(pool) = pool().await else { return };
    let mut setup = pool.acquire().await.expect("connection");
    let account = fresh_account(&mut setup, "race").await;
    let seed_key = key();
    let (seed, _codes) = enrolled(&mut setup, &seed_key, &account).await;
    drop(setup);
    drop(seed_key);

    let at = OffsetDateTime::now_utc() + Duration::seconds(30);
    let code = code_at(&seed, at);

    let attempt = |pool: PgPool, code: String, key: SeedKey, id: String| async move {
        let mut conn = pool.acquire().await.expect("connection");
        let mut tx = conn.begin().await.expect("begin");
        let outcome = verify_code(&mut tx, &key, &id, &code, at).await;
        tx.commit().await.expect("commit");
        outcome.is_ok()
    };

    let (first, second) = tokio::join!(
        attempt(pool.clone(), code.clone(), key(), account.id.clone()),
        attempt(pool.clone(), code.clone(), key(), account.id.clone()),
    );
    assert_eq!(
        usize::from(first) + usize::from(second),
        1,
        "exactly one of two concurrent uses of one code may succeed (got {first}/{second})"
    );
}

/// Overwriting a live seed from an unauthenticated session would make the second factor the FIRST
/// factor: take the mailbox, sign in, enrol your own authenticator, hold every scope.
#[tokio::test]
async fn re_enrolment_over_a_live_factor_needs_the_current_factor() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let account = fresh_account(&mut conn, "reenrol").await;
    let key = key();
    let (_seed, old_codes) = enrolled(&mut conn, &key, &account).await;
    let now = OffsetDateTime::now_utc();

    let mut tx = conn.begin().await.expect("begin");
    let refused = begin_enrolment(&mut tx, &key, &account, "Ever Now test", false, now).await;
    tx.rollback().await.expect("rollback");
    assert!(
        matches!(refused, Err(EverNowError::Conflict(_))),
        "re-enrolling over a live factor without presenting one must be refused, got {refused:?}"
    );

    // The control: the same call from a session that HAS presented the factor succeeds. Without
    // this, a `begin_enrolment` that always failed would pass the assertion above.
    let (new_seed, fresh) = replacement(&mut conn, &key, &account).await;
    assert_eq!(fresh.len(), totp::RECOVERY_CODE_COUNT);

    // And once it is confirmed the old set is dead. D99 §1 requires it; the no-removal rule forbids
    // deleting the rows, so they are superseded and simply never match again.
    let mut tx = conn.begin().await.expect("begin");
    confirm_enrolment(
        &mut tx,
        &key,
        &account.id,
        &code_at(&new_seed, now),
        true,
        now,
    )
    .await
    .expect("confirm the new factor");
    tx.commit().await.expect("commit");

    let mut tx = conn.begin().await.expect("begin");
    let stale = consume_recovery_code(&mut tx, &account.id, &old_codes[0], now).await;
    tx.commit().await.expect("commit");
    assert!(
        matches!(stale, Err(EverNowError::Invalid(_))),
        "a recovery code from the superseded set must not work, got {stale:?}"
    );

    // The control for THAT: a code from the new set does work.
    let mut tx = conn.begin().await.expect("begin");
    consume_recovery_code(&mut tx, &account.id, &fresh[0], now)
        .await
        .expect("a current recovery code must work");
    tx.commit().await.expect("commit");

    // The superseded rows are still there — revoked, not removed.
    let kept: i64 = sqlx::query(
        "SELECT count(*)::bigint AS n FROM account_recovery_code
          WHERE account_id = $1 AND superseded_at IS NOT NULL",
    )
    .bind(&account.id)
    .fetch_one(&mut *conn)
    .await
    .expect("query")
    .try_get("n")
    .expect("n");
    assert_eq!(
        kept,
        i64::try_from(totp::RECOVERY_CODE_COUNT).expect("ten fits"),
        "superseded codes are kept, stamped — the no-removal rule covers data"
    );
}

/// A person who begins a replacement and does not finish still has the authenticator and the
/// recovery codes they had, and a wrong code at the confirmation changes nothing.
#[tokio::test]
async fn a_replacement_nobody_confirms_leaves_the_factor_and_its_codes_in_force() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let account = fresh_account(&mut conn, "abandon").await;
    let key = key();
    let (old_seed, old_codes) = enrolled(&mut conn, &key, &account).await;
    let (new_seed, new_codes) = replacement(&mut conn, &key, &account).await;
    assert_ne!(old_seed, new_seed);

    let state = factor_state(&mut conn, &account.id)
        .await
        .expect("state")
        .expect("a factor");
    assert!(
        state.is_enrolled() && state.replacement_pending,
        "{state:?}"
    );
    assert_eq!(state.recovery_codes_remaining, 10, "the live set's codes");

    // The step after the one the enrolment spent.
    let later = OffsetDateTime::now_utc() + Duration::seconds(30);
    let mut tx = conn.begin().await.expect("begin");
    let wrong = confirm_enrolment(
        &mut tx,
        &key,
        &account.id,
        &code_at(&old_seed, later),
        true,
        later,
    )
    .await;
    assert!(
        matches!(wrong, Err(EverNowError::Invalid(_))),
        "a code of the old authenticator confirmed the new one: {wrong:?}"
    );
    verify_code(
        &mut tx,
        &key,
        &account.id,
        &code_at(&old_seed, later),
        later,
    )
    .await
    .expect("the authenticator in use still works");
    let early = consume_recovery_code(&mut tx, &account.id, &new_codes[0], later).await;
    assert!(
        matches!(early, Err(EverNowError::Invalid(_))),
        "a code of the waiting set worked before it was confirmed: {early:?}"
    );
    consume_recovery_code(&mut tx, &account.id, &old_codes[0], later)
        .await
        .expect("a recovery code in use still works");
    tx.commit().await.expect("commit");
}

/// Confirmed, the replacement is the factor: the old authenticator opens nothing and the code that
/// confirmed it cannot be presented again.
#[tokio::test]
async fn a_confirmed_replacement_ends_the_authenticator_it_replaced() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let account = fresh_account(&mut conn, "swap").await;
    let key = key();
    let (old_seed, _) = enrolled(&mut conn, &key, &account).await;
    let (new_seed, _) = replacement(&mut conn, &key, &account).await;

    let now = OffsetDateTime::now_utc();
    let code = code_at(&new_seed, now);
    let mut tx = conn.begin().await.expect("begin");
    confirm_enrolment(&mut tx, &key, &account.id, &code, true, now)
        .await
        .expect("confirm the replacement");
    let replayed = confirm_enrolment(&mut tx, &key, &account.id, &code, true, now).await;
    assert!(
        matches!(replayed, Err(EverNowError::Invalid(_))),
        "the same code confirmed twice: {replayed:?}"
    );
    let later = now + Duration::seconds(30);
    let old = verify_code(
        &mut tx,
        &key,
        &account.id,
        &code_at(&old_seed, later),
        later,
    )
    .await;
    assert!(
        matches!(old, Err(EverNowError::Invalid(_))),
        "the replaced authenticator still works: {old:?}"
    );
    verify_code(
        &mut tx,
        &key,
        &account.id,
        &code_at(&new_seed, later),
        later,
    )
    .await
    .expect("the new authenticator works");
    tx.commit().await.expect("commit");

    let state = factor_state(&mut conn, &account.id)
        .await
        .expect("state")
        .expect("a factor");
    assert!(
        state.is_enrolled() && !state.replacement_pending,
        "{state:?}"
    );
}

/// Returns once the connection waits for a lock somebody else holds.
async fn until_it_waits(pool: &PgPool, connection: i32) {
    for _ in 0..200 {
        let waits: bool = sqlx::query_scalar(
            "SELECT COALESCE(wait_event_type = 'Lock', false) FROM pg_stat_activity WHERE pid = $1",
        )
        .bind(connection)
        .fetch_one(pool)
        .await
        .expect("the connection's state");
        if waits {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("the second tab never waited for the first");
}

/// Two tabs: one confirms a replacement while the other begins the next. The codes the first one just
/// showed are the live ones, and they stay live.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_replacement_begun_while_another_is_confirmed_leaves_its_codes_in_force() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let key = key();
    let account = fresh_account(&mut conn, "twotabs").await;
    enrolled(&mut conn, &key, &account).await;
    let (new_seed, new_codes) = replacement(&mut conn, &key, &account).await;
    let later = OffsetDateTime::now_utc() + Duration::seconds(30);

    let mut tx = conn.begin().await.expect("begin");
    let code = code_at(&new_seed, later);
    confirm_enrolment(&mut tx, &key, &account.id, &code, true, later)
        .await
        .expect("confirm the first replacement");
    let mut second = pool.acquire().await.expect("connection");
    let second_id: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *second)
        .await
        .expect("the second tab's connection");
    let second_tab = tokio::spawn({
        let account = account.clone();
        async move {
            replacement(&mut second, &self::key(), &account).await;
        }
    });
    until_it_waits(&pool, second_id).await;
    tx.commit().await.expect("commit");
    second_tab.await.expect("the second tab");

    let mut tx = conn.begin().await.expect("begin");
    consume_recovery_code(&mut tx, &account.id, &new_codes[0], later)
        .await
        .expect("the codes of the confirmed replacement work");
    tx.rollback().await.expect("rollback");
}

/// Whoever holds a lost phone and a signed-in browser can begin a replacement. The owner's recovery
/// ends it with the factor it was begun over.
#[tokio::test]
async fn a_recovery_drops_a_replacement_begun_over_the_lost_factor() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let account = fresh_account(&mut conn, "thief").await;
    let key = key();
    let (_, old_codes) = enrolled(&mut conn, &key, &account).await;
    let (thiefs_seed, _) = replacement(&mut conn, &key, &account).await;

    let now = OffsetDateTime::now_utc();
    let mut tx = conn.begin().await.expect("begin");
    consume_recovery_code(&mut tx, &account.id, &old_codes[0], now)
        .await
        .expect("the owner recovers");
    let confirmed = confirm_enrolment(
        &mut tx,
        &key,
        &account.id,
        &code_at(&thiefs_seed, now),
        true,
        now,
    )
    .await;
    assert!(
        matches!(confirmed, Err(EverNowError::Invalid(_))),
        "a replacement begun before the recovery was confirmed after it: {confirmed:?}"
    );
    tx.commit().await.expect("commit");
    let state = factor_state(&mut conn, &account.id)
        .await
        .expect("state")
        .expect("a row");
    assert!(
        !state.is_enrolled() && state.retired && !state.replacement_pending,
        "{state:?}"
    );
}

/// Rewriting the seed de-authenticates every session of that account, and only that account.
///
/// Otherwise the session that just used a recovery code would still count as "has presented the
/// factor" against a seed it has never seen — which is exactly how a recovery flow turns into a
/// bypass.
#[tokio::test]
async fn rewriting_the_seed_clears_verification_on_every_session_of_that_account() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let key = key();
    let now = OffsetDateTime::now_utc();

    let subject = fresh_account(&mut conn, "clear").await;
    let bystander = fresh_account(&mut conn, "bystander").await;
    let (_seed, _codes) = enrolled(&mut conn, &key, &subject).await;

    let mut tx = conn.begin().await.expect("begin");
    let one = create_admin_session(&mut tx, &subject.id, now)
        .await
        .expect("session");
    let two = create_admin_session(&mut tx, &subject.id, now)
        .await
        .expect("session");
    let other = create_admin_session(&mut tx, &bystander.id, now)
        .await
        .expect("session");
    for token in [&one.raw, &two.raw, &other.raw] {
        mark_session_verified(&mut tx, token, now)
            .await
            .expect("verify");
    }
    tx.commit().await.expect("commit");

    // The premise: all three are verified before the rewrite. Without this the assertions below
    // would hold for a system that never verified anything.
    for token in [&one.raw, &two.raw, &other.raw] {
        assert!(
            session_context(&mut conn, token, now)
                .await
                .expect("context")
                .expect("live")
                .totp_verified_at
                .is_some(),
            "the premise: every session starts verified"
        );
    }

    // Begun, it has rewritten nothing yet: the factor these sessions presented is still the factor.
    let (new_seed, _) = replacement(&mut conn, &key, &subject).await;
    for token in [&one.raw, &two.raw] {
        assert!(
            session_context(&mut conn, token, now)
                .await
                .expect("context")
                .expect("live")
                .totp_verified_at
                .is_some(),
            "a replacement nobody confirmed signed a session out of its factor"
        );
    }

    let mut tx = conn.begin().await.expect("begin");
    confirm_enrolment(
        &mut tx,
        &key,
        &subject.id,
        &code_at(&new_seed, now),
        true,
        now,
    )
    .await
    .expect("confirm the new factor");
    tx.commit().await.expect("commit");

    for token in [&one.raw, &two.raw] {
        assert!(
            session_context(&mut conn, token, now)
                .await
                .expect("context")
                .expect("live")
                .totp_verified_at
                .is_none(),
            "a new seed de-authenticates every session of its own account"
        );
    }
    assert!(
        session_context(&mut conn, &other.raw, now)
            .await
            .expect("context")
            .expect("live")
            .totp_verified_at
            .is_some(),
        "another account's sessions must be untouched — the control that stops this being a \
         global logout"
    );
}

/// A recovery code is spent exactly once, and spending one presumes the device is gone: the factor
/// goes back to un-enrolled, so every grant is inert until a fresh seed is enrolled.
#[tokio::test]
async fn a_recovery_code_is_single_use_and_forces_re_enrolment() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let account = fresh_account(&mut conn, "recover").await;
    let key = key();
    let (seed, codes) = enrolled(&mut conn, &key, &account).await;
    let now = OffsetDateTime::now_utc();

    let mut tx = conn.begin().await.expect("begin");
    consume_recovery_code(&mut tx, &account.id, &codes[0], now)
        .await
        .expect("the first use of a code must work");
    tx.commit().await.expect("commit");

    assert!(
        !factor_state(&mut conn, &account.id)
            .await
            .expect("state")
            .expect("a factor")
            .is_enrolled(),
        "recovery presumes the device is lost; leaving the old seed live would leave a credential \
         nobody controls"
    );

    // The seed is retired with it: a code that is CORRECT for the lost authenticator cannot
    // confirm the old factor back into service. Without this, whoever holds the lost device and a
    // session turns it on again, and the owner's own enrolment then needs the thief's code.
    let old_code = code_at(&seed, now);
    let mut tx = conn.begin().await.expect("begin");
    let confirmed = confirm_enrolment(&mut tx, &key, &account.id, &old_code, true, now).await;
    tx.commit().await.expect("commit");
    assert!(
        matches!(&confirmed, Err(EverNowError::Invalid(why)) if why.contains("recovery code")),
        "the lost authenticator's code must not re-confirm the factor, got {confirmed:?}"
    );
    assert!(
        !factor_state(&mut conn, &account.id)
            .await
            .expect("state")
            .expect("a factor")
            .is_enrolled()
    );

    // A factor that is off has nothing to recover: the same code, and an unused one, are both
    // refused, and the unused one is NOT spent by the attempt.
    for code in [&codes[0], &codes[1]] {
        let mut tx = conn.begin().await.expect("begin");
        let again = consume_recovery_code(&mut tx, &account.id, code, now).await;
        tx.commit().await.expect("commit");
        assert!(
            matches!(again, Err(EverNowError::Conflict(_))),
            "nothing to recover on a factor that is off, got {again:?}"
        );
    }
    let spent: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM account_recovery_code WHERE account_id = $1 AND used_at IS NOT NULL",
    )
    .bind(&account.id)
    .fetch_one(&mut *conn)
    .await
    .expect("count");
    assert_eq!(spent, 1, "one code was spent, and only one");

    // The way out is a new enrolment, which needs no old code. With the new factor live, the
    // spent code and the rest of its set are refused as codes that are not usable, and the lost
    // authenticator still passes nothing.
    let (new_seed, new_codes) = enrolled(&mut conn, &key, &account).await;
    assert_ne!(new_seed, seed);
    for code in [&codes[0], &codes[1]] {
        let mut tx = conn.begin().await.expect("begin");
        let again = consume_recovery_code(&mut tx, &account.id, code, now).await;
        tx.commit().await.expect("commit");
        assert!(
            matches!(again, Err(EverNowError::Invalid(_))),
            "a code of a superseded set must never work again, got {again:?}"
        );
    }
    // The control: a code of the NEW set works, so the refusals above are about those codes.
    let mut tx = conn.begin().await.expect("begin");
    consume_recovery_code(&mut tx, &account.id, &new_codes[0], now)
        .await
        .expect("a code of the current set must work");
    tx.commit().await.expect("commit");
}

/// Guessing is bounded, the bound is shared between the two lanes, and it expires.
///
/// Shared, because otherwise an attacker gets one budget for codes and another for recovery codes.
/// Expiring, because D97 §1.3 makes a permanent lock its own outage: five wrong codes must not
/// hand anyone a denial of service against the only human with `/admin`.
#[tokio::test]
async fn wrong_codes_lock_the_factor_across_both_lanes_and_the_lock_expires() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let account = fresh_account(&mut conn, "lockout").await;
    let key = key();
    let (seed, codes) = enrolled(&mut conn, &key, &account).await;
    let now = OffsetDateTime::now_utc() + Duration::seconds(30);

    for attempt in 0..FAILURE_LIMIT {
        let mut tx = conn.begin().await.expect("begin");
        let wrong = verify_code(&mut tx, &key, &account.id, "000000", now).await;
        tx.commit().await.expect("commit");
        assert!(
            matches!(wrong, Err(EverNowError::Invalid(_))),
            "attempt {attempt} should be a plain refusal, got {wrong:?}"
        );
    }

    let mut tx = conn.begin().await.expect("begin");
    let locked = verify_code(&mut tx, &key, &account.id, &code_at(&seed, now), now).await;
    tx.commit().await.expect("commit");
    assert!(
        matches!(locked, Err(EverNowError::TooMany(_))),
        "past the limit even a CORRECT code is refused, got {locked:?}"
    );

    // Shared budget: the recovery lane is locked by the same counter.
    let mut tx = conn.begin().await.expect("begin");
    let recovery_locked = consume_recovery_code(&mut tx, &account.id, &codes[0], now).await;
    tx.commit().await.expect("commit");
    assert!(
        matches!(recovery_locked, Err(EverNowError::TooMany(_))),
        "the lockout must cover recovery too, or it is two budgets, got {recovery_locked:?}"
    );

    // The control, and the reason the lock expires: past the window the same correct code works.
    let after = now + ever_now_auth::staff::FAILURE_LOCKOUT + Duration::seconds(30);
    let mut tx = conn.begin().await.expect("begin");
    verify_code(&mut tx, &key, &account.id, &code_at(&seed, after), after)
        .await
        .expect("the lock must lift on its own");
    tx.commit().await.expect("commit");
}

/// D97 §1's "shorter session TTL", as a number rather than an intention.
#[tokio::test]
async fn a_staff_session_is_hours_not_a_month() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let account = fresh_account(&mut conn, "ttl").await;
    let now = OffsetDateTime::now_utc();

    let mut tx = conn.begin().await.expect("begin");
    let staff = create_admin_session(&mut tx, &account.id, now)
        .await
        .expect("staff session");
    // The control: an ordinary session, minted through the same store, keeps the public TTL and
    // the public audience.
    let ordinary = ever_now_auth::create_session(&mut tx, &account.id, now)
        .await
        .expect("ordinary session");
    tx.commit().await.expect("commit");

    assert_eq!(staff.expires_at - now, STAFF_SESSION_TTL);
    assert_eq!(ordinary.expires_at - now, ever_now_auth::SESSION_TTL);
    assert!(
        STAFF_SESSION_TTL < ever_now_auth::SESSION_TTL,
        "the staff TTL must be the shorter one"
    );

    let staff_context = session_context(&mut conn, &staff.raw, now)
        .await
        .expect("context")
        .expect("live");
    assert_eq!(staff_context.audience, AUDIENCE_ADMIN);
    assert!(staff_context.is_admin_audience());
    assert!(staff_context.within_staff_ttl(now));
    assert!(
        !staff_context.within_staff_ttl(now + STAFF_SESSION_TTL + Duration::seconds(1)),
        "the age check is measured from creation, not from expiry"
    );

    let public_context = session_context(&mut conn, &ordinary.raw, now)
        .await
        .expect("context")
        .expect("live");
    assert!(
        !public_context.is_admin_audience(),
        "a session minted on the public origin can never be an admin one"
    );
}

/// `clear_factor_verification` is called on every seed rewrite; this pins its own contract so a
/// refactor cannot quietly turn it into a no-op that the enrolment test would still pass.
#[tokio::test]
async fn clearing_verification_reports_how_many_sessions_it_touched() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let account = fresh_account(&mut conn, "count").await;
    let now = OffsetDateTime::now_utc();

    let mut tx = conn.begin().await.expect("begin");
    let one = create_admin_session(&mut tx, &account.id, now)
        .await
        .expect("session");
    let two = create_admin_session(&mut tx, &account.id, now)
        .await
        .expect("session");
    let _unverified = create_admin_session(&mut tx, &account.id, now)
        .await
        .expect("session");
    mark_session_verified(&mut tx, &one.raw, now)
        .await
        .expect("verify");
    mark_session_verified(&mut tx, &two.raw, now)
        .await
        .expect("verify");
    tx.commit().await.expect("commit");

    let cleared = clear_factor_verification(&mut conn, &account.id)
        .await
        .expect("clear");
    assert_eq!(cleared, 2, "only the verified sessions are counted");
    let again = clear_factor_verification(&mut conn, &account.id)
        .await
        .expect("clear");
    assert_eq!(
        again, 0,
        "the control: it is idempotent, not a blanket update"
    );
}
