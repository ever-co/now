// SPDX-License-Identifier: Apache-2.0
//! Capability scopes and their audit table against real Postgres (D82).
//!
//! Three properties this file exists to pin, each with the control that stops it passing
//! vacuously: the vocabulary is closed **in the database** and not only in Rust; a grant is
//! revoked and never deleted; and `staff_audit` cannot be edited by anyone, including the account
//! the row is about.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use ever_now_auth::{
    Account, Scope,
    scopes::{all_grants, grant_scope, holds_scope, live_scopes, lock_live_scope, revoke_scope},
};
use ever_now_db::{PgPool, apply as apply_migrations, connect, core_migration_set};
use sqlx::{Acquire as _, PgConnection, Row as _};
use time::OffsetDateTime;
use ulid::Ulid;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — capability scopes are a security path"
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

async fn fresh_account(conn: &mut PgConnection, label: &str) -> Account {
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
    let email = format!("{label}-{nanos}-{seq}@example.test");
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

/// The Rust enum and the database `CHECK` are two halves of one closed vocabulary. If they drift,
/// one of them is decorative — and the one that matters is the database's, because the hand
/// bootstrap writes through no Rust code at all.
#[tokio::test]
async fn the_database_accepts_exactly_the_scopes_the_enum_names() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let holder = fresh_account(&mut conn, "vocab").await;

    // Every scope the enum knows must insert. This is the control for the refusal below: a CHECK
    // that rejected everything would pass a refusal-only test.
    for scope in Scope::ALL {
        sqlx::query(
            "INSERT INTO account_scope (account_id, scope, granted_by) VALUES ($1, $2, $1)",
        )
        .bind(&holder.id)
        .bind(scope.as_str())
        .execute(&mut *conn)
        .await
        .unwrap_or_else(|error| panic!("`{scope}` must be storable: {error}"));
    }

    for unknown in [
        "staff",
        "is_staff",
        "moderation",
        "scope.grant.all",
        "MODERATION.REVIEW",
    ] {
        let refused = sqlx::query(
            "INSERT INTO account_scope (account_id, scope, granted_by) VALUES ($1, $2, $1)",
        )
        .bind(&holder.id)
        .bind(unknown)
        .execute(&mut *conn)
        .await;
        assert!(
            refused.is_err(),
            "`{unknown}` is not in the vocabulary and the database must refuse it"
        );
    }

    let held = live_scopes(&mut conn, &holder.id).await.expect("scopes");
    assert_eq!(
        held.len(),
        Scope::ALL.len(),
        "every scope the enum names, and nothing an unknown string smuggled in"
    );
}

/// **The vocabulary is closed in THREE places, not two.**
///
/// The enum and the `CHECK` are held equal by the test above. The third is the hand bootstrap
/// (`crates/db/bootstrap/staff_scope_bootstrap.sql`), which is the one writer with no Rust code
/// in front of it: it grants a literal list, so a capability added to the enum and the CHECK but
/// not to that list produces an owner account silently missing it — and nobody notices until the
/// day somebody needs the capability and cannot grant it, because `scope.grant` is implied by
/// nothing and the bootstrap is the only way in.
///
/// Not a database test: it reads two files and compares them, so it runs everywhere.
#[test]
fn the_hand_bootstrap_grants_every_scope_the_enum_names() {
    const BOOTSTRAP: &str = include_str!("../../db/bootstrap/staff_scope_bootstrap.sql");
    let cte = BOOTSTRAP
        .split_once("every_scope (scope) AS (")
        .and_then(|(_, rest)| {
            rest.split_once(
                "
)",
            )
        })
        .map_or("", |(head, _)| head);
    assert!(
        cte.contains('\''),
        "could not find the bootstrap's scope list — every assertion below would be vacuous"
    );
    for scope in Scope::ALL {
        assert!(
            cte.contains(&format!("'{}'", scope.as_str())),
            "the hand bootstrap does not grant `{scope}`, so the first staff account would not \
             hold it and nothing could grant it afterwards. Add it to \
             crates/db/bootstrap/staff_scope_bootstrap.sql."
        );
    }
    // The control: a spelling the vocabulary does not contain must NOT be found, or the loop
    // above would pass over a file that simply mentions every string in the language.
    assert!(
        !cte.contains("'seller.species'"),
        "the search is matching things that are not there — the loop above proves nothing"
    );
}

/// A repeated grant is idempotent, and — the part that matters — does not move `granted_at`.
///
/// That column is a fact about when this authority began. A retry that quietly rewrote it would
/// make "how long has this person been able to read the ledger" unanswerable, which is one of the
/// two questions the grant table exists to answer.
#[tokio::test]
async fn an_idempotent_re_grant_does_not_rewrite_when_the_authority_began() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let holder = fresh_account(&mut conn, "idem").await;
    let admin = fresh_account(&mut conn, "idem-granter").await;
    let now = OffsetDateTime::now_utc();

    let mut tx = conn.begin().await.expect("begin");
    assert!(
        grant_scope(&mut tx, &holder.id, Scope::LedgerRead, &admin.id, now)
            .await
            .expect("grant"),
        "a first grant changes the table"
    );
    assert!(
        !grant_scope(
            &mut tx,
            &holder.id,
            Scope::LedgerRead,
            &admin.id,
            now + time::Duration::hours(1)
        )
        .await
        .expect("grant"),
        "re-granting a live scope changes nothing"
    );
    tx.commit().await.expect("commit");

    let granted_at: OffsetDateTime =
        sqlx::query("SELECT granted_at FROM account_scope WHERE account_id = $1 AND scope = $2")
            .bind(&holder.id)
            .bind(Scope::LedgerRead.as_str())
            .fetch_one(&mut *conn)
            .await
            .expect("row")
            .try_get("granted_at")
            .expect("granted_at");
    // Compared with a tolerance, not for equality: `timestamptz` stores microseconds and
    // `OffsetDateTime` carries nanoseconds, so a round trip truncates. The claim under test is
    // "the second grant did not move this", and the hour-apart timestamps make that unambiguous.
    assert!(
        (granted_at - now).abs() < time::Duration::seconds(1),
        "the stored grant time is the FIRST one ({granted_at} vs {now})"
    );
    assert!(
        granted_at < now + time::Duration::minutes(30),
        "an idempotent re-grant must not rewrite history to its own timestamp"
    );
    assert!(
        holds_scope(&mut conn, &holder.id, Scope::LedgerRead)
            .await
            .expect("holds"),
        "and the grant is, of course, live"
    );
}

/// Revocation stamps, it does not delete — and a re-grant reinstates the same row rather than
/// starting a second history.
#[tokio::test]
async fn a_grant_is_revoked_and_reinstated_but_never_removed() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let holder = fresh_account(&mut conn, "grant").await;
    let admin = fresh_account(&mut conn, "granter").await;
    let now = OffsetDateTime::now_utc();

    let mut tx = conn.begin().await.expect("begin");
    grant_scope(&mut tx, &holder.id, Scope::LedgerRead, &admin.id, now)
        .await
        .expect("grant");
    tx.commit().await.expect("commit");
    assert!(
        holds_scope(&mut conn, &holder.id, Scope::LedgerRead)
            .await
            .expect("holds"),
        "the premise: the grant is live before it is revoked"
    );

    let mut tx = conn.begin().await.expect("begin");
    assert!(
        revoke_scope(&mut tx, &holder.id, Scope::LedgerRead, &admin.id, now)
            .await
            .expect("revoke")
    );
    assert!(
        !revoke_scope(&mut tx, &holder.id, Scope::LedgerRead, &admin.id, now)
            .await
            .expect("revoke"),
        "revoking a revoked grant is a no-op, not an error"
    );
    tx.commit().await.expect("commit");

    assert!(
        !holds_scope(&mut conn, &holder.id, Scope::LedgerRead)
            .await
            .expect("holds")
    );
    let kept: i64 = sqlx::query(
        "SELECT count(*)::bigint AS n FROM account_scope
          WHERE account_id = $1 AND scope = $2 AND revoked_at IS NOT NULL AND revoked_by = $3",
    )
    .bind(&holder.id)
    .bind(Scope::LedgerRead.as_str())
    .bind(&admin.id)
    .fetch_one(&mut *conn)
    .await
    .expect("query")
    .try_get("n")
    .expect("n");
    assert_eq!(
        kept, 1,
        "the row stays, stamped — no DELETE anywhere in this path"
    );

    // And it comes back: a re-grant clears the stamps rather than leaving a dead row in the way.
    let later = now + time::Duration::days(1);
    let mut tx = conn.begin().await.expect("begin");
    assert!(
        grant_scope(&mut tx, &holder.id, Scope::LedgerRead, &admin.id, later)
            .await
            .expect("regrant")
    );
    tx.commit().await.expect("commit");
    assert!(
        holds_scope(&mut conn, &holder.id, Scope::LedgerRead)
            .await
            .expect("holds")
    );

    let grants = all_grants(&mut conn).await.expect("grants");
    let mine = grants
        .iter()
        .find(|grant| grant.account_id == holder.id && grant.scope == Scope::LedgerRead)
        .expect("the grant is listed");
    assert!(mine.revoked_at.is_none());
    assert!(
        !mine.factor_enrolled,
        "no factor was enrolled, so this grant is listed as inert — which is what makes an \
         un-enrolled holder visible on the desk"
    );
}

/// An audit table a compromised staff account can edit is not an audit table.
#[tokio::test]
async fn staff_audit_rows_cannot_be_changed_or_removed() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let actor = fresh_account(&mut conn, "audited").await;
    let id = Ulid::new().to_string();

    // The control: appending works. Without it, "UPDATE fails" would also be true of a table that
    // does not exist.
    sqlx::query(
        "INSERT INTO staff_audit (id, actor_id, scope, action, target_kind, target_id, outcome)
         VALUES ($1, $2, 'ledger.read', 'ledger.list', 'ledger', 'all', 'allowed')",
    )
    .bind(&id)
    .bind(&actor.id)
    .execute(&mut *conn)
    .await
    .expect("appending must work");

    let updated = sqlx::query("UPDATE staff_audit SET outcome = 'denied' WHERE id = $1")
        .bind(&id)
        .execute(&mut *conn)
        .await;
    assert!(updated.is_err(), "an audit row must not be editable");

    let deleted = sqlx::query("DELETE FROM staff_audit WHERE id = $1")
        .bind(&id)
        .execute(&mut *conn)
        .await;
    assert!(deleted.is_err(), "an audit row must not be removable");

    let survives: i64 = sqlx::query("SELECT count(*)::bigint AS n FROM staff_audit WHERE id = $1")
        .bind(&id)
        .fetch_one(&mut *conn)
        .await
        .expect("query")
        .try_get("n")
        .expect("n");
    assert_eq!(survives, 1, "the row is still there after both attempts");

    // An outcome outside the two the column admits is refused as well — the audit's own
    // vocabulary is closed for the same reason the scopes' is.
    let bad_outcome = sqlx::query(
        "INSERT INTO staff_audit (id, actor_id, scope, action, target_kind, target_id, outcome)
         VALUES ($1, $2, 'ledger.read', 'x', 'ledger', 'all', 'maybe')",
    )
    .bind(Ulid::new().to_string())
    .bind(&actor.id)
    .execute(&mut *conn)
    .await;
    assert!(bad_outcome.is_err(), "'maybe' is not an outcome");
}

/// Spec 019 US7 AC4, the deterministic half: a revocation that commits FIRST means the action
/// writes nothing at all.
#[tokio::test]
async fn a_revocation_that_lands_first_stops_the_action() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let holder = fresh_account(&mut conn, "revrace").await;
    let admin = fresh_account(&mut conn, "revracer").await;
    let now = OffsetDateTime::now_utc();

    let mut tx = conn.begin().await.expect("begin");
    grant_scope(&mut tx, &holder.id, Scope::AppealRule, &admin.id, now)
        .await
        .expect("grant");
    tx.commit().await.expect("commit");

    // The control first: while the grant is live, the lock is taken and the action may proceed.
    let mut tx = conn.begin().await.expect("begin");
    lock_live_scope(&mut tx, &holder.id, Scope::AppealRule)
        .await
        .expect("a live grant must lock");
    tx.commit().await.expect("commit");

    let mut tx = conn.begin().await.expect("begin");
    revoke_scope(&mut tx, &holder.id, Scope::AppealRule, &admin.id, now)
        .await
        .expect("revoke");
    tx.commit().await.expect("commit");

    let mut tx = conn.begin().await.expect("begin");
    let refused = lock_live_scope(&mut tx, &holder.id, Scope::AppealRule).await;
    tx.rollback().await.expect("rollback");
    assert!(
        refused.is_err(),
        "once revoked, the action's own transaction must refuse — 'writes neither'"
    );
}

/// The blocking half of the same rule: while an action holds the grant, a revocation WAITS. That
/// is what makes "observes the current grant and writes the action/audit together" true rather
/// than merely likely.
#[tokio::test]
async fn a_revocation_waits_for_an_action_already_holding_the_grant() {
    let Some(pool) = pool().await else { return };
    let mut setup = pool.acquire().await.expect("connection");
    let holder = fresh_account(&mut setup, "lockwait").await;
    let admin = fresh_account(&mut setup, "lockwaiter").await;
    let now = OffsetDateTime::now_utc();

    let mut tx = setup.begin().await.expect("begin");
    grant_scope(&mut tx, &holder.id, Scope::EvidenceReview, &admin.id, now)
        .await
        .expect("grant");
    tx.commit().await.expect("commit");
    drop(setup);

    let mut acting = pool.acquire().await.expect("connection");
    let mut action_tx = acting.begin().await.expect("begin");
    lock_live_scope(&mut action_tx, &holder.id, Scope::EvidenceReview)
        .await
        .expect("lock");

    // The revocation runs on its own task and its own connection, so the deadline below observes
    // it rather than cancelling it: a timed-out `revoke` future dropped mid-query would leave a
    // half-used connection behind and the second half of this test would be measuring that
    // instead of the lock.
    let mut revocation = {
        let pool = pool.clone();
        let holder_id = holder.id.clone();
        let admin_id = admin.id.clone();
        tokio::spawn(async move {
            let mut conn = pool.acquire().await.expect("connection");
            let mut tx = conn.begin().await.expect("begin");
            let done = revoke_scope(&mut tx, &holder_id, Scope::EvidenceReview, &admin_id, now)
                .await
                .expect("revoke");
            tx.commit().await.expect("commit");
            done
        })
    };

    let early = tokio::time::timeout(std::time::Duration::from_millis(750), &mut revocation).await;
    assert!(
        early.is_err(),
        "the revocation must WAIT while an action holds the grant; it finished with {early:?}"
    );

    // Releasing the action lets it through — the control that proves the wait above was a lock and
    // not a broken query.
    action_tx.commit().await.expect("commit");
    let done = tokio::time::timeout(std::time::Duration::from_secs(10), revocation)
        .await
        .expect("the revocation must proceed once the action commits")
        .expect("the revoking task must not panic");
    assert!(done, "and it must actually revoke");
}
