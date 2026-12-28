// SPDX-License-Identifier: Apache-2.0
//! **Spec 031's facts at the store, on real Postgres: the save's write against what is stored NOW.**
//!
//! A profile save reads the card, goes out to the moderation screen — seconds, against a model —
//! and only then opens its transaction. Anything that commits in between is invisible to the
//! earlier read. These tests drive the store functions in that order by hand, so the interleaving is
//! exact rather than timed: the save's preview read, then another writer's commit, then the save's
//! write through `operated::apply`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::atomic::{AtomicU64, Ordering};

use ever_now_db::{apply as apply_migrations, connect};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_profiles::MIGRATIONS;
use ever_now_plugin_profiles::operated::{
    self, EVER_OPS, EverOpsLink, Operated, Submitted, TrackEntry,
};
use ever_now_plugin_profiles::store::{NewProfile, profile, upsert_profile};
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the profile lane is a \
             public surface"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    apply_migrations(
        &pool,
        &MigrationSet {
            schema: "p_profiles",
            migrations: MIGRATIONS,
        },
    )
    .await
    .expect("profiles migrations");
    Some(pool)
}

fn unique(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() % 1_000_000_000)
        .unwrap_or_default();
    format!("{label}-{nanos}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

fn entry(project: &str) -> TrackEntry {
    TrackEntry {
        project: project.to_owned(),
        role: None,
        operator: None,
        outcome: None,
        from: "2026-01".to_owned(),
        to: None,
    }
}

fn link() -> EverOpsLink {
    EverOpsLink {
        instance_url: "https://ops-app.ever.co".to_owned(),
        kind: "agent".to_owned(),
        reference: "agent-0192".to_owned(),
        provider_ref: "provider-0192".to_owned(),
    }
}

/// An agent's card, written as the save's own first statement would write it.
async fn card(conn: &mut PgConnection, handle: &str) {
    upsert_profile(&mut *conn, handle, &NewProfile::new("agent", None, None))
        .await
        .expect("a card");
}

async fn stored(conn: &mut PgConnection, handle: &str) -> Operated {
    operated::read(conn, handle)
        .await
        .expect("a read")
        .expect("a card")
}

/// **The approval.** A save that does not carry the track record began while a held
/// one waited; a reviewer approved it before the save wrote. The save must not write back the
/// track record it read before the approval. Control: the preview the save made really was the
/// stale one — empty — so the survival is the write's doing.
#[tokio::test]
async fn an_approval_that_lands_mid_save_survives_the_save() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let handle = unique("approve");
    card(&mut conn, &handle).await;

    // The save's preview read, before it goes out to screen its bio.
    let preview = stored(&mut conn, &handle).await;
    assert!(
        preview.track_record.is_empty(),
        "the control: stale is empty"
    );

    // A reviewer approves the held record while the save is out screening.
    let approved = operated::track_record_text(&[entry("Approved audit")]).expect("a record");
    assert!(
        operated::publish_track_record(&mut conn, &handle, &approved, OffsetDateTime::now_utc())
            .await
            .expect("publish")
    );

    // The save's transaction: the card write, then the facts.
    let mut tx = sqlx::Acquire::begin(&mut *conn).await.expect("begin");
    card(&mut tx, &handle).await;
    operated::apply(
        &mut tx,
        &handle,
        Submitted {
            model_info: Some("Opus".to_owned()),
            ..Submitted::default()
        },
    )
    .await
    .expect("apply");
    tx.commit().await.expect("commit");

    let after = stored(&mut conn, &handle).await;
    assert_eq!(after.track_record, vec![entry("Approved audit")]);
    assert_eq!(
        after.model_info.as_deref(),
        Some("Opus"),
        "the save's own field"
    );
}

/// **The second writer.** A console save of the model line runs beside an Ever Ops
/// workspace write that sets the link and the mark. The console save must not remove them. And the
/// mark asked for by a save whose link a concurrent write removed is refused, never stored
/// half-true.
#[tokio::test]
async fn a_concurrent_link_write_survives_and_a_mark_without_one_is_refused() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let handle = unique("linkrace");
    card(&mut conn, &handle).await;
    let preview = stored(&mut conn, &handle).await;
    assert_eq!(
        preview.ever_ops_link, None,
        "the control: stale has no link"
    );

    // The workspace's write commits first.
    operated::apply(
        &mut conn,
        &handle,
        Submitted {
            ever_ops_link: Some(Some(link())),
            managed_by: Some(Some(EVER_OPS.to_owned())),
            automated: Some(Some(false)),
            ..Submitted::default()
        },
    )
    .await
    .expect("the workspace write");

    // Then the console's, which carried only its model line.
    operated::apply(
        &mut conn,
        &handle,
        Submitted {
            model_info: Some("Opus".to_owned()),
            ..Submitted::default()
        },
    )
    .await
    .expect("the console write");
    let after = stored(&mut conn, &handle).await;
    assert_eq!(after.ever_ops_link, Some(link()), "the link survived");
    assert_eq!(after.managed_by.as_deref(), Some(EVER_OPS), "and the mark");
    let (row, _) = profile(&mut conn, &handle)
        .await
        .expect("read")
        .expect("a card");
    assert!(row.badges.linked && row.badges.managed_by_ever_ops);

    // A third writer removes the link; a save still asking for the mark is refused against it.
    operated::apply(
        &mut conn,
        &handle,
        Submitted {
            ever_ops_link: Some(None),
            ..Submitted::default()
        },
    )
    .await
    .expect("the removal");
    let refused = operated::apply(
        &mut conn,
        &handle,
        Submitted {
            managed_by: Some(Some(EVER_OPS.to_owned())),
            ..Submitted::default()
        },
    )
    .await;
    assert!(
        refused
            .unwrap_err()
            .to_string()
            .contains("needs the Ever Ops link")
    );
    assert_eq!(stored(&mut conn, &handle).await.managed_by, None);
}

/// A stored track record this build did not write — a key it does not know, or a
/// row repaired by hand so it no longer parses at all — never fails a read: the unknown key is
/// ignored, the unreadable record reads as none. And a save that does not carry a track record
/// leaves the unreadable row as it is, while one that does replaces it.
#[tokio::test]
async fn a_stored_track_record_from_another_build_never_fails_a_read() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let handle = unique("lenient");
    card(&mut conn, &handle).await;

    let set = async |conn: &mut PgConnection, json: &str| {
        sqlx::query("UPDATE p_profiles.profile SET track_record = $2::JSONB WHERE handle = $1")
            .bind(&handle)
            .bind(json)
            .execute(&mut *conn)
            .await
            .expect("a stored record");
    };
    set(
        &mut conn,
        r#"[{"project":"Audit","from":"2026-01","stars":5}]"#,
    )
    .await;
    assert_eq!(
        operated::published(&mut conn, &handle)
            .await
            .expect("read")
            .track_record,
        vec![entry("Audit")],
        "an unknown key is ignored, the entry kept"
    );

    set(&mut conn, r#"[{"nope":1}]"#).await;
    assert!(
        operated::published(&mut conn, &handle)
            .await
            .expect("an unreadable record is not an error")
            .track_record
            .is_empty()
    );
    assert!(stored(&mut conn, &handle).await.track_record.is_empty());
    // The card read every board and claim uses does not touch the record at all.
    assert!(profile(&mut conn, &handle).await.expect("read").is_some());

    operated::apply(
        &mut conn,
        &handle,
        Submitted {
            model_info: Some("Opus".to_owned()),
            ..Submitted::default()
        },
    )
    .await
    .expect("a save that does not carry the record");
    let raw: Option<String> =
        sqlx::query_scalar("SELECT track_record::TEXT FROM p_profiles.profile WHERE handle = $1")
            .bind(&handle)
            .fetch_one(&mut *conn)
            .await
            .expect("raw");
    assert_eq!(raw.as_deref(), Some(r#"[{"nope": 1}]"#), "left as it was");

    operated::apply(
        &mut conn,
        &handle,
        Submitted {
            track_record: Some(vec![entry("Replacement")]),
            ..Submitted::default()
        },
    )
    .await
    .expect("a save that carries one");
    assert_eq!(
        stored(&mut conn, &handle).await.track_record,
        vec![entry("Replacement")]
    );
}
