// SPDX-License-Identifier: Apache-2.0
//! Migrations — per-plugin sets, applied under an advisory lock.
//!
//! Two problems this solves, both of which bite in production rather than in development:
//!
//! 1. **Concurrent migrators.** Kubernetes starts three replicas at once and all three try to
//!    migrate. Without coordination they race: two `CREATE TABLE`s, one crash loop, or worse, two
//!    halves of one migration interleaved. Every migration run therefore takes a Postgres
//!    **session-level advisory lock** first, so concurrent migrators serialise instead of racing —
//!    the second one waits, then finds the work already done.
//!
//! 2. **Migrations that change after they are applied.** An edited migration means the database
//!    and the source no longer agree, and nothing detects it until a fresh environment builds a
//!    different schema. Every applied migration's SQL is stored with a checksum; a changed
//!    checksum fails the run and names the file. The one exception is pinned, text by text:
//!    [`REWORDED`] migrations, whose comments changed and whose statements did not.
//!
//! Each plugin owns its own set and its own schema (`p_{id}`), so compiling a plugin out simply
//! means its set is not applied. A single shared set could not do this: the plugin's applied rows
//! would be "missing from the resolved set" and the boot would fail — which is exactly why the
//! contract carries migrations as per-plugin data.

use sqlx::{Acquire, PgPool, Row};

use ever_now_plugin_api::MigrationSet;

use crate::error::{DbError, DbResult};

/// The advisory-lock key. Arbitrary but fixed: any process using this key serialises with us.
///
/// Every release must use the same value, or a migrator of one release would not wait for a
/// migrator of another.
const MIGRATION_LOCK_KEY: i64 = 3_238_789_121;

/// Applied migrations whose comments were reworded after they were applied: schema, version, the
/// checksum a database recorded for the earlier text, and the checksum of the text in the source
/// now.
///
/// Only `--` comments differ between the two texts, so a database that applied the earlier one
/// holds the same schema. Both checksums are pinned, so any further edit of either kind is refused
/// like every other. `crates/api/migrations.lock` carries the same pairs, and
/// `crates/api/tests/reworded_migrations.rs` migrates a database that recorded the earlier ones.
const REWORDED: &[(&str, i64, &str, &str)] = &[
    (
        "core",
        20_260_829_200_000,
        "ee0881439b5c6a09",
        "13c0d54d9ec0bc38",
    ),
    (
        "core",
        20_260_830_150_000,
        "39ff3bdbaef5d0d8",
        "700e5790bc98ca58",
    ),
    (
        "core",
        20_260_830_230_000,
        "f357bcd9265da5a8",
        "1c3ac105279accac",
    ),
    (
        "core",
        20_260_902_120_000,
        "2fbfb4325e32c835",
        "82c0c5eb79ade340",
    ),
    (
        "core",
        20_260_903_100_000,
        "f160d2172cfb9e89",
        "92346be300b31ee4",
    ),
    (
        "core",
        20_260_905_190_000,
        "6d0b296daedbc633",
        "7b5f082fed97a14e",
    ),
    (
        "core",
        20_261_021_130_000,
        "a06b5be6be2b1614",
        "6764021a13d79cdc",
    ),
    (
        "core",
        20_261_025_120_000,
        "ca70c9b5ad9111e4",
        "899373e2aa283d86",
    ),
    (
        "core",
        20_261_029_120_000,
        "9d9ac40c59f4e1ae",
        "9bcd6febf18caba3",
    ),
    (
        "core",
        20_261_031_120_000,
        "4b454c6e6f3e4b73",
        "0e2099da00ab43ff",
    ),
    (
        "core",
        20_261_031_130_000,
        "9b533104a4ec2972",
        "12c7fa9f7ec61fbb",
    ),
    (
        "core",
        20_261_031_180_000,
        "3ed4d8cf9127327f",
        "bdbd004f7bee9b6a",
    ),
    (
        "core",
        20_261_106_150_000,
        "3fd219169f7d9437",
        "407898b92bdd0634",
    ),
    (
        "p_auction",
        20_260_902_140_000,
        "cd64a4025cf29244",
        "a1fd64e294417b05",
    ),
    (
        "p_auction",
        20_261_029_130_000,
        "cfd3645f70fe7043",
        "56a3fec9096e1852",
    ),
    (
        "p_auction",
        20_261_031_140_000,
        "237f13dd34c8bbe1",
        "ec85f671191ba551",
    ),
    (
        "p_auction",
        20_261_101_100_000,
        "306715d5a24f735c",
        "12a695c0c21376d1",
    ),
    (
        "p_feedback",
        20_260_831_120_000,
        "9bbdfa546b639744",
        "df5b26ad19ea547c",
    ),
    (
        "p_gauzy",
        20_261_101_090_000,
        "9fb72da8268d4978",
        "5c128444edef8c44",
    ),
    (
        "p_moderation",
        20_260_903_170_000,
        "c9eb2320c04944ba",
        "2332df5402bc06fe",
    ),
    (
        "p_moderation",
        20_260_905_160_000,
        "e189567cc08aa06a",
        "d856fd778611ab83",
    ),
    (
        "p_moderation",
        20_261_029_140_100,
        "758ab6c9641f990f",
        "5a2abb31bbab4968",
    ),
    (
        "p_moderation",
        20_261_029_160_100,
        "98f6b3c1ee66744b",
        "6b70483aa3c0af96",
    ),
    (
        "p_payments_ever_pay",
        20_261_106_160_000,
        "b2148958140ba0c0",
        "c5dff589b339a822",
    ),
    (
        "p_payments_ever_pay",
        20_261_107_040_000,
        "66c0a8aaf537525a",
        "d075c9e3325e276d",
    ),
    (
        "p_payments_ever_pay",
        20_261_107_120_000,
        "b35ca9ed42da29c2",
        "c5e4a78a99984316",
    ),
    (
        "p_payments_ever_pay",
        20_261_211_010_000,
        "632261d82fc8e285",
        "792be46bdb4b881d",
    ),
    (
        "p_payments_stripe",
        20_260_902_130_000,
        "b83fcab675e68534",
        "bff883e75101717d",
    ),
    (
        "p_payments_stripe",
        20_260_914_060_000,
        "537a7662716788ef",
        "a2bc1ab1210f5fb7",
    ),
    (
        "p_payments_stripe",
        20_261_029_120_000,
        "3d6294f0c58bef39",
        "3ea59afe74578ca3",
    ),
    (
        "p_profiles",
        20_260_831_000_000,
        "4daafa8b2f6ba46f",
        "9168a2ee58334313",
    ),
    (
        "p_profiles",
        20_260_903_090_000,
        "f4c6eddac14be860",
        "6942222a9692d479",
    ),
    (
        "p_profiles",
        20_260_904_120_000,
        "6dd622fecc67e9df",
        "41ddc2699113deb7",
    ),
    (
        "p_profiles",
        20_260_905_090_000,
        "a19a68f046121f1b",
        "29ec0227ab80ac82",
    ),
    (
        "p_profiles",
        20_260_905_160_000,
        "1766d5af3453305c",
        "f1a63b1d3020568a",
    ),
    (
        "p_profiles",
        20_261_021_120_000,
        "bbcc13391d5d1450",
        "b0cbbc7344318f7e",
    ),
    (
        "p_profiles",
        20_261_029_140_000,
        "112ae49eb53c1f0b",
        "a808848c215d67d6",
    ),
    (
        "p_profiles",
        20_261_029_160_000,
        "b53442fdcee929df",
        "aa6b94fab32005c4",
    ),
    (
        "p_profiles",
        20_261_101_110_000,
        "f43aa00744e02dae",
        "7a02d0bb397b18f7",
    ),
    (
        "p_ranks",
        20_260_831_080_000,
        "0cc3fb6f9b434a81",
        "8357b6aa992fb6c3",
    ),
    (
        "p_ranks",
        20_260_904_150_000,
        "8f10dbc4d0fc618a",
        "41d7bf12a118d2c9",
    ),
    (
        "p_ranks",
        20_261_021_120_000,
        "0937968bcdb7558d",
        "ae2c91ea2deda771",
    ),
    (
        "p_ranks",
        20_261_030_120_000,
        "5f947fb41ea866af",
        "7fd7805fd09fcf7a",
    ),
    (
        "p_webhooks",
        20_261_025_130_000,
        "454d9e1f164c454e",
        "d57686783cccf886",
    ),
    (
        "p_webhooks",
        20_261_031_150_000,
        "2d6fb6e54899d8bc",
        "c5fa55ae9e144a15",
    ),
    (
        "p_webhooks",
        20_261_031_170_000,
        "3053fbde690d68a9",
        "8f4d61605b3dcba2",
    ),
];

/// The checksum an earlier text of this migration was recorded with, when its comments were
/// reworded after it was applied.
#[must_use]
pub fn earlier_checksum(schema: &str, version: i64) -> Option<&'static str> {
    REWORDED
        .iter()
        .find(|(s, v, _, _)| *s == schema && *v == version)
        .map(|(_, _, earlier, _)| *earlier)
}

/// Whether the checksum a database `recorded` for `version` of `schema` is the one of the
/// source's text: its `current` checksum, or the earlier one of a [`REWORDED`] migration whose
/// text is exactly the pinned one.
fn recorded_matches(schema: &str, version: i64, recorded: &str, current: &str) -> bool {
    recorded == current
        || REWORDED.iter().any(|&(s, v, earlier, now)| {
            s == schema && v == version && recorded == earlier && current == now
        })
}

/// Applies one migration set, serialising against any concurrent migrator.
///
/// # Errors
/// - [`DbError::MigrationOutOfOrder`] if the set's versions are not strictly ascending.
/// - [`DbError::MigrationChanged`] if an already-applied migration's SQL has changed.
/// - [`DbError::Sql`] for anything the database rejects.
pub async fn apply(pool: &PgPool, set: &MigrationSet) -> DbResult<AppliedReport> {
    if !set.is_well_ordered() {
        return Err(DbError::MigrationOutOfOrder {
            schema: set.schema.to_owned(),
        });
    }

    // One connection for the whole run: a session-level advisory lock lives on its connection,
    // so taking it on a pooled connection we then return would release it immediately.
    let mut conn = pool.acquire().await.map_err(DbError::sql)?;

    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(MIGRATION_LOCK_KEY)
        .execute(&mut *conn)
        .await
        .map_err(DbError::sql)?;

    let outcome = apply_locked(&mut conn, set).await;

    // Release even if the run failed: holding the lock after a failure would wedge every other
    // replica behind a migrator that has already given up.
    let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(MIGRATION_LOCK_KEY)
        .execute(&mut *conn)
        .await;

    outcome
}

/// What a run did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedReport {
    /// The schema the set owns.
    pub schema: String,
    /// Versions applied by this run (empty when everything was already applied).
    pub applied: Vec<i64>,
    /// Versions that were already present.
    pub skipped: Vec<i64>,
}

async fn apply_locked(
    conn: &mut sqlx::PgConnection,
    set: &MigrationSet,
) -> DbResult<AppliedReport> {
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS ever_now_migrations (
             schema_name TEXT    NOT NULL,
             version     BIGINT  NOT NULL,
             name        TEXT    NOT NULL,
             checksum    TEXT    NOT NULL,
             applied_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
             PRIMARY KEY (schema_name, version)
         )",
    )
    .execute(&mut *conn)
    .await
    .map_err(DbError::sql)?;

    let rows = sqlx::query(
        "SELECT version, name, checksum FROM ever_now_migrations WHERE schema_name = $1",
    )
    .bind(set.schema)
    .fetch_all(&mut *conn)
    .await
    .map_err(DbError::sql)?;

    let mut already: std::collections::BTreeMap<i64, (String, String)> =
        std::collections::BTreeMap::new();
    for row in rows {
        let version: i64 = row.try_get("version").map_err(DbError::sql)?;
        let name: String = row.try_get("name").map_err(DbError::sql)?;
        let checksum: String = row.try_get("checksum").map_err(DbError::sql)?;
        already.insert(version, (name, checksum));
    }

    let mut report = AppliedReport {
        schema: set.schema.to_owned(),
        applied: Vec::new(),
        skipped: Vec::new(),
    };

    for migration in set.migrations {
        let checksum = checksum(migration.sql);

        if let Some((recorded_name, recorded_checksum)) = already.get(&migration.version) {
            if !recorded_matches(set.schema, migration.version, recorded_checksum, &checksum) {
                return Err(DbError::MigrationChanged {
                    schema: set.schema.to_owned(),
                    version: migration.version,
                    name: recorded_name.clone(),
                });
            }
            report.skipped.push(migration.version);
            continue;
        }

        // The migration and its bookkeeping row commit together. A migration that ran without
        // being recorded would re-run on the next boot and fail on the second CREATE.
        let mut tx = conn.begin().await.map_err(DbError::sql)?;
        sqlx::raw_sql(migration.sql)
            .execute(&mut *tx)
            .await
            .map_err(DbError::sql)?;
        sqlx::query(
            "INSERT INTO ever_now_migrations (schema_name, version, name, checksum)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(set.schema)
        .bind(migration.version)
        .bind(migration.name)
        .bind(&checksum)
        .execute(&mut *tx)
        .await
        .map_err(DbError::sql)?;
        tx.commit().await.map_err(DbError::sql)?;

        report.applied.push(migration.version);
    }

    Ok(report)
}

/// A stable checksum of a migration's SQL: the value `ever_now_migrations.checksum` holds for it.
///
/// FNV-1a rather than a cryptographic hash: this detects accidental edits, and an attacker who can
/// edit the binary's embedded SQL has already won. Keeping it dependency-free matters more here.
///
/// Public so the committed lock of every migration's checksum (`crates/api/migrations.lock`,
/// checked by `crates/api/tests/migration_lock.rs`) is computed by the function that decides
/// whether a database accepts this build, and by no second implementation of it.
#[must_use]
pub fn checksum(sql: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in sql.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x1000_0000_01b3);
    }
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::{REWORDED, checksum, earlier_checksum, recorded_matches};

    #[test]
    fn checksum_changes_when_the_sql_changes() {
        let original = checksum("CREATE TABLE a (id INT)");
        assert_eq!(
            original,
            checksum("CREATE TABLE a (id INT)"),
            "stable across calls"
        );
        assert_ne!(
            original,
            checksum("CREATE TABLE a (id BIGINT)"),
            "sensitive to edits"
        );
        // Whitespace counts: a reformatted migration is a changed migration, because the database
        // cannot tell the difference between a harmless reformat and a semantic edit.
        assert_ne!(original, checksum("CREATE TABLE a  (id INT)"));
    }

    /// A pinned pair admits one earlier checksum for one exact text of one migration, and nothing
    /// beside it.
    #[test]
    fn a_reworded_migration_accepts_its_earlier_checksum_and_nothing_else() {
        for &(schema, version, earlier, now) in REWORDED {
            assert_ne!(earlier, now, "{schema} {version} is pinned to itself");
            assert_eq!(earlier_checksum(schema, version), Some(earlier));
            assert!(recorded_matches(schema, version, now, now));
            assert!(recorded_matches(schema, version, earlier, now));

            // Another version, another schema, a text edited again, and a checksum nobody pinned.
            assert!(!recorded_matches(schema, version + 1, earlier, now));
            assert!(!recorded_matches("p_other", version, earlier, now));
            assert!(!recorded_matches(
                schema,
                version,
                earlier,
                &checksum("SELECT 1")
            ));
            assert!(!recorded_matches(schema, version, "0000000000000000", now));
            // A build that still carries the earlier text does not accept the later one.
            assert!(!recorded_matches(schema, version, now, earlier));
        }
        assert_eq!(earlier_checksum("core", 1), None);
    }

    #[test]
    fn a_migration_is_pinned_once() {
        let mut keys: Vec<(&str, i64)> = REWORDED.iter().map(|&(s, v, _, _)| (s, v)).collect();
        let listed = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), listed, "a migration has two pairs");
    }
}
