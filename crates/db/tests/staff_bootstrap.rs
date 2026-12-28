// SPDX-License-Identifier: Apache-2.0
//! The hand bootstrap that creates the FIRST scope grant (D82 §4), executed rather than described.
//!
//! `scope.grant` is implied by no other capability, so nobody can grant it without already holding
//! it, and the first row has to be written from outside the application. That statement is the one
//! piece of this system nobody exercises until the day it matters — which is exactly when a
//! runbook that has never run is discovered to be wrong. So it lives in a file
//! (`crates/db/bootstrap/staff_scope_bootstrap.sql`), the migration's own comment points at it,
//! and this test runs the same bytes the operator will.
//!
//! Deliberately no `ever-now-auth` here: this crate is `ever-now-auth`'s dev-dependency, and taking
//! the reverse edge would put a cycle in the workspace graph that `tools/check-crate-tiers.mjs`
//! would (rightly) fail. Accounts are inserted directly, which is also closer to what a bootstrap
//! actually faces.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use ever_now_db::{PgPool, apply as apply_migrations, connect, core_migration_set};
use sqlx::Row as _;

/// The runbook itself. `include_str!` means this test cannot drift from the file an operator runs:
/// edit the SQL and this test runs the edit.
const BOOTSTRAP: &str = include_str!("../bootstrap/staff_scope_bootstrap.sql");

/// How many capabilities the bootstrap statement actually names.
///
/// Read off the statement rather than written down beside it: the counts below are what prove the
/// run granted and audited everything it set out to, and a literal `9` turns that into a claim
/// about a number somebody typed once. Its `every_scope` CTE is a `VALUES ('a'), ('b'), …` list,
/// so the quoted strings on those lines are the vocabulary it grants.
fn scopes_named_by_the_bootstrap() -> i64 {
    let cte = BOOTSTRAP
        .split_once("every_scope (scope) AS (")
        .and_then(|(_, rest)| {
            rest.split_once(
                "
)",
            )
        })
        .map_or("", |(head, _)| head);
    let named = cte.matches('\'').count() / 2;
    assert!(
        named > 1,
        "could not read the scope list out of the bootstrap statement — this helper would \
         otherwise make both assertions below vacuous"
    );
    i64::try_from(named).unwrap_or(i64::MAX)
}

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        eprintln!("SKIPPED: DATABASE_URL is not set — this test requires real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    Some(pool)
}

async fn insert_account(pool: &PgPool, email: &str) -> String {
    let id = ulid::Ulid::new().to_string();
    sqlx::query("INSERT INTO account (id, email) VALUES ($1, $2)")
        .bind(&id)
        .bind(email)
        .execute(pool)
        .await
        .expect("account");
    id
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

async fn count(pool: &PgPool, sql: &'static str, id: &str) -> i64 {
    sqlx::query(sql)
        .bind(id)
        .fetch_one(pool)
        .await
        .expect("query")
        .try_get::<i64, _>("n")
        .expect("n")
}

const LIVE_GRANTS: &str = "SELECT count(*)::bigint AS n FROM account_scope
                            WHERE account_id = $1 AND revoked_at IS NULL";
const BOOTSTRAP_AUDIT: &str = "SELECT count(*)::bigint AS n FROM staff_audit
                                WHERE actor_id = $1 AND action = 'scope.bootstrap'";

/// The runbook grants every scope, audits each, is idempotent, and leaves the account **inert**.
#[tokio::test]
async fn the_bootstrap_grants_every_scope_audits_each_one_and_repeats_safely() {
    let Some(pool) = pool().await else { return };
    let email = unique_email("bootstrap-owner");
    let owner = insert_account(&pool, &email).await;

    sqlx::query(BOOTSTRAP)
        .bind(&email)
        .execute(&pool)
        .await
        .expect("the bootstrap statement must run as written");

    assert_eq!(
        count(&pool, LIVE_GRANTS, &owner).await,
        scopes_named_by_the_bootstrap(),
        "every capability the statement names, granted in one run — counted from the statement \
         itself rather than from a literal, so adding a tenth scope to it cannot leave this \
         assertion quietly measuring nine. That the statement names the whole vocabulary is a \
         separate assertion, in crates/auth/tests/staff_scopes.rs, where the enum is visible"
    );
    assert_eq!(
        count(&pool, BOOTSTRAP_AUDIT, &owner).await,
        scopes_named_by_the_bootstrap(),
        "spec 019 US7 AC5: grant administration may not disappear from the audit, and a \
         bootstrap that skipped the log would be exactly that"
    );

    // `granted_by` is the account itself. There is no prior grantor, and naming one would be a lie
    // in the very log this capability exists to produce.
    let self_granted = count(
        &pool,
        "SELECT count(*)::bigint AS n FROM account_scope WHERE account_id = $1 AND granted_by = $1",
        &owner,
    )
    .await;
    assert_eq!(
        self_granted,
        scopes_named_by_the_bootstrap(),
        "the bootstrap grants to itself, openly"
    );

    // Idempotent: running it twice is a no-op, and — importantly — does not double the audit.
    sqlx::query(BOOTSTRAP)
        .bind(&email)
        .execute(&pool)
        .await
        .expect("re-run");
    assert_eq!(
        count(&pool, LIVE_GRANTS, &owner).await,
        scopes_named_by_the_bootstrap()
    );
    assert_eq!(
        count(&pool, BOOTSTRAP_AUDIT, &owner).await,
        scopes_named_by_the_bootstrap(),
        "a second run grants nothing, so it must audit nothing"
    );

    // And the whole point of D97 §1: the grants are INERT. No factor exists, so nothing here has
    // created a privileged account anyone can use.
    let factors = count(
        &pool,
        "SELECT count(*)::bigint AS n FROM account_totp WHERE account_id = $1",
        &owner,
    )
    .await;
    assert_eq!(
        factors, 0,
        "the bootstrap must not enrol anything; the grants stay inert until the owner does"
    );

    // The audit rows are the real thing, not a placeholder: outcome and scope are the values the
    // rest of the system writes.
    let row = sqlx::query(
        "SELECT scope, outcome, target_kind, detail FROM staff_audit
          WHERE actor_id = $1 AND action = 'scope.bootstrap' LIMIT 1",
    )
    .bind(&owner)
    .fetch_one(&pool)
    .await
    .expect("an audit row");
    assert_eq!(
        row.try_get::<String, _>("scope").expect("scope"),
        "scope.grant"
    );
    assert_eq!(
        row.try_get::<String, _>("outcome").expect("outcome"),
        "allowed"
    );
    assert_eq!(
        row.try_get::<String, _>("target_kind").expect("kind"),
        "scope"
    );
    let detail: serde_json::Value = row.try_get("detail").expect("detail");
    assert_eq!(detail["bootstrap"], serde_json::json!(true));
}

/// The control the test above needs: an address with no account grants nothing, audits nothing,
/// and — the part that would be far worse — does not quietly match some *other* account.
///
/// The bystander is what makes that last claim checkable. Counting rows table-wide would not: the
/// suite runs in parallel and another test's grants land between the two counts, which is a test
/// that fails for a reason unrelated to what it asserts. (It did, once, on the first full run.)
#[tokio::test]
async fn the_bootstrap_does_nothing_for_an_unknown_address() {
    let Some(pool) = pool().await else { return };
    let bystander = insert_account(&pool, &unique_email("bystander")).await;

    let done = sqlx::query(BOOTSTRAP)
        .bind(unique_email("nobody-at-all"))
        .execute(&pool)
        .await
        .expect("an unknown address is not an error");
    assert_eq!(done.rows_affected(), 0, "nothing granted, nothing audited");

    assert_eq!(
        count(&pool, LIVE_GRANTS, &bystander).await,
        0,
        "an unmatched address must not fall through onto another account"
    );
    assert_eq!(count(&pool, BOOTSTRAP_AUDIT, &bystander).await, 0);

    // …and the control for THAT: the same statement, given the bystander's own address, does grant.
    // Without it, a statement that matched nothing ever would pass everything above.
    let email = sqlx::query("SELECT email FROM account WHERE id = $1")
        .bind(&bystander)
        .fetch_one(&pool)
        .await
        .expect("row")
        .try_get::<String, _>("email")
        .expect("email");
    sqlx::query(BOOTSTRAP)
        .bind(&email)
        .execute(&pool)
        .await
        .expect("run");
    assert_eq!(
        count(&pool, LIVE_GRANTS, &bystander).await,
        scopes_named_by_the_bootstrap()
    );
}
