// SPDX-License-Identifier: Apache-2.0
//! **A database that recorded a migration's earlier checksum still migrates**, and no other
//! mismatch gets through.
//!
//! The runner pins a list of migrations whose comments were reworded after they were applied
//! (`REWORDED` in `crates/db/src/migrate.rs`). The unit tests there check the pairs; this file
//! checks the thing they are for, on real Postgres and with the sets the API applies at boot: a
//! database holding the earlier checksums boots this build, applies nothing twice, and one changed
//! checksum anywhere still refuses.
//!
//! Each test has a database of its own. The tracking table is shared by every test on
//! `DATABASE_URL`, and these rewrite its rows.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use ever_now_api::plugins::migration_sets;
use ever_now_db::{DbError, connect, earlier_checksum};
use sqlx::postgres::PgConnectOptions;
use sqlx::{AssertSqlSafe, PgPool, Row};

/// A fresh, empty database beside the one `DATABASE_URL` names, or why the test cannot run.
async fn own_database(name: &str) -> Option<(PgPool, PgPool, String)> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — this file is the \
             only proof that a deployed database accepts a reworded migration"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — this test requires real Postgres");
        return None;
    };
    let admin = connect(&url, 1).await.expect("unreachable database");
    let database = format!("ever_now_reworded_{name}_{}", std::process::id());
    // The name is generated here, not by input — audited, hence AssertSqlSafe.
    for statement in [
        format!("DROP DATABASE IF EXISTS {database} WITH (FORCE)"),
        format!("CREATE DATABASE {database}"),
    ] {
        sqlx::raw_sql(AssertSqlSafe(statement))
            .execute(&admin)
            .await
            .expect("the test role may create a database");
    }
    let options: PgConnectOptions = url.parse().expect("DATABASE_URL parses");
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(2)
        .connect_with(options.database(&database))
        .await
        .expect("the new database is reachable");
    Some((admin, pool, database))
}

async fn drop_database(admin: &PgPool, pool: PgPool, database: &str) {
    pool.close().await;
    sqlx::raw_sql(AssertSqlSafe(format!(
        "DROP DATABASE IF EXISTS {database} WITH (FORCE)"
    )))
    .execute(admin)
    .await
    .expect("the test's database is dropped");
}

/// What a boot does: every set, in the API's order. `(applied, skipped)`, or the first refusal.
async fn boot(pool: &PgPool) -> Result<(usize, usize), DbError> {
    let mut counts = (0, 0);
    for set in migration_sets() {
        let report = ever_now_db::apply(pool, &set).await?;
        counts.0 += report.applied.len();
        counts.1 += report.skipped.len();
    }
    Ok(counts)
}

async fn recorded(pool: &PgPool) -> Vec<(String, i64, String)> {
    sqlx::query("SELECT schema_name, version, checksum FROM ever_now_migrations ORDER BY 1, 2")
        .fetch_all(pool)
        .await
        .expect("the tracking table is readable")
        .into_iter()
        .map(|row| (row.get(0), row.get(1), row.get(2)))
        .collect()
}

/// Makes the tracking table what a database migrated before the rewording holds, and says how many
/// rows that changed. The statements are the same in both texts, so the checksums are the whole
/// difference.
async fn record_earlier_checksums(pool: &PgPool) -> usize {
    let mut changed = 0;
    for (schema, version, _) in recorded(pool).await {
        if let Some(earlier) = earlier_checksum(&schema, version) {
            sqlx::query(
                "UPDATE ever_now_migrations SET checksum = $3
                 WHERE schema_name = $1 AND version = $2",
            )
            .bind(&schema)
            .bind(version)
            .bind(earlier)
            .execute(pool)
            .await
            .expect("the tracking table is writable");
            changed += 1;
        }
    }
    changed
}

#[tokio::test]
async fn a_database_that_recorded_the_earlier_checksums_boots() {
    let Some((admin, pool, database)) = own_database("boots").await else {
        return;
    };
    let (applied, skipped) = boot(&pool).await.expect("an empty database migrates");
    assert_eq!(skipped, 0);

    let changed = record_earlier_checksums(&pool).await;
    assert!(
        changed >= 20,
        "only {changed} earlier checksums were recorded"
    );
    let before = recorded(&pool).await;

    // Twice, as two restarts would: the second run reads what the first one left.
    for _ in 0..2 {
        assert_eq!(
            boot(&pool)
                .await
                .expect("the earlier checksums are accepted"),
            (0, applied),
            "a migration was applied a second time"
        );
    }
    assert_eq!(
        recorded(&pool).await,
        before,
        "the runner must not rewrite the history it accepts"
    );
    drop_database(&admin, pool, &database).await;
}

/// The control: with every earlier checksum accepted, one that nobody pinned is still refused — on
/// a reworded migration and on one whose text never changed.
#[tokio::test]
async fn any_other_checksum_is_still_refused() {
    let Some((admin, pool, database)) = own_database("refuses").await else {
        return;
    };
    boot(&pool).await.expect("an empty database migrates");
    record_earlier_checksums(&pool).await;

    let rows = recorded(&pool).await;
    let reworded = rows
        .iter()
        .find(|(schema, version, _)| earlier_checksum(schema, *version).is_some())
        .expect("a reworded migration");
    let plain = rows
        .iter()
        .find(|(schema, version, _)| earlier_checksum(schema, *version).is_none())
        .expect("a migration nobody reworded");
    // The earlier checksum of one migration is no pass for another, so the plain one gets it.
    for (row, wrong) in [(reworded, "0000000000000000"), (plain, reworded.2.as_str())] {
        let (schema, version, kept) = row;
        let set = |checksum: String| {
            sqlx::query(
                "UPDATE ever_now_migrations SET checksum = $3
                 WHERE schema_name = $1 AND version = $2",
            )
            .bind(schema)
            .bind(version)
            .bind(checksum)
            .execute(&pool)
        };
        set(wrong.to_owned()).await.expect("recorded");
        let refused = boot(&pool).await.expect_err("an unknown checksum");
        assert!(
            matches!(
                &refused,
                DbError::MigrationChanged { schema: s, version: v, .. } if s == schema && v == version
            ),
            "got {refused:?}"
        );
        set(kept.clone()).await.expect("restored");
    }
    boot(&pool)
        .await
        .expect("and nothing else was wrong with it");
    drop_database(&admin, pool, &database).await;
}
