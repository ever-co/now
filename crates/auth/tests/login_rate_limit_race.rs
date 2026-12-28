// SPDX-License-Identifier: Apache-2.0
//! The per-address magic-link limit holds under concurrency, not just in sequence.
//!
//! The limit had a sequential test and passed it. An adversarial audit ignored the sequence and
//! sent sixty-four requests for one address at once: at a limit of five, **ten** sign-in mails went
//! out. Counting and then inserting is not atomic, and every request that read the count before the
//! first insert committed saw the same stale number.
//!
//! That is worse than an off-by-one. The overshoot is however many requests fit between the read
//! and the commit, which is a quantity the ATTACKER sets by opening more connections — so the real
//! limit was "as many mails as you can ask for in parallel", and the person whose inbox receives
//! them never agreed to any of it.
//!
//! Ten was the mild reading. Removing the lock again to prove this test can fail sent **32 of 32**,
//! three runs out of three: the audit's sixty-four requests were competing for a narrower pool than
//! these thirty-two, so its number understated the defect rather than measuring its ceiling. There
//! is no ceiling to measure, which is the point.
//!
//! Two tests, and the second matters as much as the first. One proves the limit binds when every
//! request names the same address. The other proves it does not bind when they name different
//! ones — because "refuse almost everything" would satisfy the first test perfectly while breaking
//! every honest login on the instance.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::Arc;

use ever_now_auth::{LOGIN_ISSUE_LIMIT, issue_login};
use ever_now_core::EverNowError;
use ever_now_db::{PgPool, apply as apply_migrations, connect, core_migration_set};
use sqlx::{Acquire as _, Row as _};
use time::OffsetDateTime;
use tokio::sync::Barrier;

/// How many requests arrive at once. Comfortably above the limit, so a run that respects it and a
/// run that does not are separated by a wide margin rather than by one row.
const WIDTH: usize = 32;

async fn pool(connections: u32) -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — a rate limit that is \
             never exercised is indistinguishable from one that does not work"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — this race requires real Postgres");
        return None;
    };
    let pool = connect(&url, connections)
        .await
        .expect("unreachable database");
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

/// What one racer did: issued, or was refused for the rate.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Issued,
    RefusedForRate,
}

/// Fire one `issue_login` per address, all released from a barrier at the same instant.
///
/// The barrier sits AFTER the connection is acquired and the transaction is open, so what the
/// racers actually share is the moment of the first statement — releasing them before they have
/// connections would just stagger them across the pool's handout and prove nothing. For the same
/// reason the pool must be wider than the race: a racer waiting for a connection that a barrier-
/// blocked peer is holding is a deadlock, not a test.
async fn race(pool: &PgPool, addresses: Vec<String>) -> Vec<Outcome> {
    let barrier = Arc::new(Barrier::new(addresses.len()));
    let mut racers = Vec::with_capacity(addresses.len());

    for email in addresses {
        let pool = pool.clone();
        let barrier = Arc::clone(&barrier);
        racers.push(tokio::spawn(async move {
            let mut conn = pool.acquire().await.expect("a connection");
            let mut tx = conn.begin().await.expect("a transaction");

            barrier.wait().await;

            let issued = issue_login(
                &mut tx,
                &email,
                "http://web.test/login/verify",
                OffsetDateTime::now_utc(),
            )
            .await;

            match issued {
                Ok(_) => {
                    tx.commit().await.expect("commit an issued link");
                    Outcome::Issued
                }
                Err(EverNowError::TooMany(_)) => {
                    // Rolled back deliberately rather than dropped: a refusal must leave no row,
                    // and letting the transaction die by drop would hide a partial write.
                    tx.rollback().await.expect("roll back a refusal");
                    Outcome::RefusedForRate
                }
                Err(other) => panic!("a login race produced an unexpected error: {other}"),
            }
        }));
    }

    let mut outcomes = Vec::new();
    for racer in racers {
        outcomes.push(racer.await.expect("a racer panicked"));
    }
    outcomes
}

async fn count(pool: &PgPool, sql: &'static str, email: &str) -> i64 {
    sqlx::query(sql)
        .bind(email)
        .fetch_one(pool)
        .await
        .expect("a count")
        .try_get::<i64, _>("n")
        .expect("a count column")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn thirty_two_simultaneous_requests_for_one_address_send_exactly_the_limit() {
    let Some(pool) = pool(u32::try_from(WIDTH).expect("a race width fits a u32") + 2).await else {
        return;
    };
    let email = unique_email("race-one-address");

    let outcomes = race(&pool, vec![email.clone(); WIDTH]).await;

    let issued = outcomes.iter().filter(|o| **o == Outcome::Issued).count();
    let limit = usize::try_from(LOGIN_ISSUE_LIMIT).expect("the limit is positive");
    assert_eq!(
        issued, limit,
        "{WIDTH} simultaneous requests for one address issued {issued} links against a limit of \
         {limit}. Every count that read before the first insert committed saw the same stale \
         number — which is the defect this test exists to hold shut, and the overshoot is set by \
         the caller's concurrency rather than by us."
    );
    assert_eq!(
        outcomes.len() - issued,
        WIDTH - limit,
        "every request past the limit must be refused for the RATE, not fail some other way"
    );

    // The census matters more than the return values: a limit that returns the right answers while
    // writing extra rows has not limited anything, and it is the ROWS that become mail.
    let tokens = count(
        &pool,
        "SELECT count(*)::bigint AS n FROM login_token WHERE email = $1",
        &email,
    )
    .await;
    let mails = count(
        &pool,
        "SELECT count(*)::bigint AS n FROM mail_outbox WHERE to_email = $1",
        &email,
    )
    .await;
    assert_eq!(
        tokens,
        i64::from(LOGIN_ISSUE_LIMIT),
        "live tokens for the address"
    );
    assert_eq!(
        mails,
        i64::from(LOGIN_ISSUE_LIMIT),
        "mails queued to the address — the number a stranger's inbox actually receives"
    );
}

/// THE CONTROL.
///
/// Without it, a limiter that refused every concurrent request would pass the test above with full
/// marks. The lock is keyed on the address, so thirty-two people signing in at the same instant
/// must all get their link; if this ever goes red, the key has stopped distinguishing addresses and
/// the whole instance logs in one at a time.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn thirty_two_simultaneous_requests_for_different_addresses_all_succeed() {
    let Some(pool) = pool(u32::try_from(WIDTH).expect("a race width fits a u32") + 2).await else {
        return;
    };
    let addresses: Vec<String> = (0..WIDTH)
        .map(|n| unique_email(&format!("race-many-{n}")))
        .collect();

    let outcomes = race(&pool, addresses.clone()).await;

    let issued = outcomes.iter().filter(|o| **o == Outcome::Issued).count();
    assert_eq!(
        issued, WIDTH,
        "{WIDTH} distinct addresses each asked once and {issued} got a link. They do not share a \
         limit, so they must not share a lock — two addresses colliding into one key would look \
         like a slow login rather than a bug."
    );

    for email in &addresses {
        let mails = count(
            &pool,
            "SELECT count(*)::bigint AS n FROM mail_outbox WHERE to_email = $1",
            email,
        )
        .await;
        assert_eq!(mails, 1, "exactly one mail for {email}");
    }
}
