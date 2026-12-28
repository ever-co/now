// SPDX-License-Identifier: Apache-2.0
//! Migration tests against **real Postgres**.
//!
//! Not SQLite, not a mock. Three behaviours here exist only in Postgres — session advisory locks,
//! transactional DDL, and the exact semantics of a serialised second migrator — and a suite that
//! substituted an embedded database would pass while testing none of them.
//!
//! Set `DATABASE_URL` to run these; they skip loudly otherwise, so a green CI run can never mean
//! "the database tests silently did nothing".

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use ever_now_db::{DbError, apply, connect};
use ever_now_plugin_api::{Migration, MigrationSet};
use sqlx::{PgPool, Row};

/// Connects, or explains precisely why the test cannot run.
async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        // Locally, skipping is a convenience. In CI it would be a lie: every test in this file
        // would report "ok" while exercising nothing, and the suite would stay green through a
        // total failure of the database layer. So CI turns the skip into a hard failure.
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — these tests require real Postgres, and silently              skipping them would make a green run meaningless"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    match connect(&url, 8).await {
        Ok(pool) => Some(pool),
        Err(error) => panic!("DATABASE_URL is set but unreachable: {error}"),
    }
}

/// Every test gets its own schema name so runs cannot collide.
fn unique_schema(prefix: &str) -> String {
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
        // The full nanos, not `subsec_nanos`: that is a u32 which wraps every second, so two
        // schemas created a second apart could already collide before concurrency entered it.
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    // An UNDERSCORE between the two fields, not a hyphen: this is a Postgres schema name, and
    // `CREATE SCHEMA p_x_123-4` is `syntax error at or near "-"` — reported against the migration's
    // own SQL at a line number that has nothing to do with it. Every other generator in the
    // workspace hyphenates; this one cannot, which is the reason to say so here.
    format!("p_{prefix}_{nanos}_{seq}")
}

fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

#[tokio::test]
async fn applies_to_an_empty_database_then_becomes_a_no_op() {
    let Some(pool) = pool().await else { return };
    let schema = leak(unique_schema("apply"));

    let set = MigrationSet {
        schema,
        migrations: leak_migrations(vec![
            Migration {
                version: 20_260_829_120_000,
                name: "create_schema",
                sql: leak(format!("CREATE SCHEMA {schema}")),
            },
            Migration {
                version: 20_260_829_130_000,
                name: "create_table",
                sql: leak(format!(
                    "CREATE TABLE {schema}.thing (id BIGINT PRIMARY KEY)"
                )),
            },
        ]),
    };

    let first = apply(&pool, &set).await.expect("first run applies");
    assert_eq!(first.applied.len(), 2, "both migrations applied");
    assert!(first.skipped.is_empty());

    // Re-running must be a no-op. Boots happen far more often than migrations.
    let second = apply(&pool, &set).await.expect("second run is a no-op");
    assert!(second.applied.is_empty(), "nothing re-applied");
    assert_eq!(
        second.skipped.len(),
        2,
        "both recognised as already applied"
    );

    let exists: bool = sqlx::query(
        "SELECT EXISTS (SELECT 1 FROM information_schema.tables
         WHERE table_schema = $1 AND table_name = 'thing')",
    )
    .bind(schema)
    .fetch_one(&pool)
    .await
    .expect("query")
    .get(0);
    assert!(
        exists,
        "the table the migration created must actually exist"
    );

    cleanup(&pool, schema).await;
}

/// The production failure this prevents: three Kubernetes replicas boot at once and all three
/// migrate. Without the advisory lock they race; with it, one wins and the others find the work
/// done. Any duplicate application shows up here as an error.
#[tokio::test]
async fn concurrent_migrators_serialise_instead_of_racing() {
    let Some(pool) = pool().await else { return };
    let schema = leak(unique_schema("race"));

    let set = MigrationSet {
        schema,
        migrations: leak_migrations(vec![Migration {
            version: 20_260_829_120_000,
            name: "create_schema",
            // No IF NOT EXISTS on purpose: if two migrators both ran this, the second fails and
            // the test catches exactly the bug the lock exists to prevent.
            sql: leak(format!("CREATE SCHEMA {schema}")),
        }]),
    };

    let runs = run_concurrently(&pool, set, 5).await;

    let successes = runs.iter().filter(|r| r.is_ok()).count();
    assert_eq!(successes, 5, "every migrator must succeed: {runs:?}");

    let applied_counts: usize = runs
        .iter()
        .filter_map(|r| r.as_ref().ok())
        .map(|report| report.applied.len())
        .sum();
    assert_eq!(
        applied_counts, 1,
        "exactly one migrator may apply the migration"
    );

    cleanup(&pool, schema).await;
}

/// A migration that changed after it was applied means the database and the source disagree about
/// the schema. Nothing else detects this until a fresh environment builds something different.
#[tokio::test]
async fn editing_an_applied_migration_is_rejected() {
    let Some(pool) = pool().await else { return };
    let schema = leak(unique_schema("edited"));

    let original = MigrationSet {
        schema,
        migrations: leak_migrations(vec![Migration {
            version: 20_260_829_120_000,
            name: "create_schema",
            sql: leak(format!("CREATE SCHEMA {schema}")),
        }]),
    };
    apply(&pool, &original).await.expect("first run");

    // Same version, different SQL — the mistake this check exists to catch.
    let edited = MigrationSet {
        schema,
        migrations: leak_migrations(vec![Migration {
            version: 20_260_829_120_000,
            name: "create_schema",
            sql: leak(format!("CREATE SCHEMA {schema} -- edited after the fact")),
        }]),
    };

    let error = apply(&pool, &edited)
        .await
        .expect_err("must refuse the edited migration");
    assert!(
        matches!(
            error,
            DbError::MigrationChanged {
                version: 20_260_829_120_000,
                ..
            }
        ),
        "got {error:?}"
    );

    cleanup(&pool, schema).await;
}

/// The control for the control: the checker must accept an *unedited* re-run, or "it rejects
/// everything" would look identical to "it rejects edits".
#[tokio::test]
async fn an_unedited_rerun_is_accepted() {
    let Some(pool) = pool().await else { return };
    let schema = leak(unique_schema("unedited"));

    let set = MigrationSet {
        schema,
        migrations: leak_migrations(vec![Migration {
            version: 20_260_829_120_000,
            name: "create_schema",
            sql: leak(format!("CREATE SCHEMA {schema}")),
        }]),
    };

    apply(&pool, &set).await.expect("first run");
    apply(&pool, &set)
        .await
        .expect("identical re-run must be accepted");

    cleanup(&pool, schema).await;
}

#[tokio::test]
async fn out_of_order_versions_are_refused_before_touching_the_database() {
    let Some(pool) = pool().await else { return };
    let schema = leak(unique_schema("order"));

    let set = MigrationSet {
        schema,
        migrations: leak_migrations(vec![
            Migration {
                version: 20,
                name: "second",
                sql: "SELECT 1",
            },
            Migration {
                version: 10,
                name: "first",
                sql: "SELECT 1",
            },
        ]),
    };

    let error = apply(&pool, &set).await.expect_err("descending versions");
    assert!(
        matches!(error, DbError::MigrationOutOfOrder { .. }),
        "got {error:?}"
    );
}

fn leak_migrations(migrations: Vec<Migration>) -> &'static [Migration] {
    Box::leak(migrations.into_boxed_slice())
}

/// Runs `n` migrators concurrently on the same set.
async fn run_concurrently(
    pool: &PgPool,
    set: MigrationSet,
    n: usize,
) -> Vec<Result<ever_now_db::AppliedReport, DbError>> {
    let mut handles = Vec::with_capacity(n);
    for _ in 0..n {
        let pool = pool.clone();
        handles.push(tokio::spawn(async move { apply(&pool, &set).await }));
    }
    let mut out = Vec::with_capacity(n);
    for handle in handles {
        out.push(handle.await.expect("migrator task panicked"));
    }
    out
}

async fn cleanup(pool: &PgPool, schema: &str) {
    // The schema name is generated by this test, not by input — audited, hence AssertSqlSafe.
    let _ = sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "DROP SCHEMA IF EXISTS {schema} CASCADE"
    )))
    .execute(pool)
    .await;
    let _ = sqlx::query("DELETE FROM ever_now_migrations WHERE schema_name = $1")
        .bind(schema)
        .execute(pool)
        .await;
}
