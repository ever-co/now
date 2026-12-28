// SPDX-License-Identifier: Apache-2.0
//! The `p_assistant` schema, held to what spec 021's data model and the rulings say it is.
//!
//! # What is proven here, and against what
//!
//! Every property is checked against a real Postgres with the plugin's own migration set applied —
//! the path a deployment's first boot takes — and every absence has its control beside it:
//!
//! - **No guest column** (D105), with the same query finding the `scope_kind` columns that exist.
//! - **No foreign key leaves `p_assistant`**, in either direction, with the same query finding the
//!   message → conversation cascade that must exist.
//! - **Usage rows carry no text** (D107): the attempt tables' columns are pinned exactly, and a
//!   conversation's delete removes its messages and previews while its usage and spend rows stay.
//! - **Every Rust spelling is the schema's spelling**: each closed set in the crate is compared with
//!   the literals in its column's CHECK, so neither side can gain a value alone.
//! - **The invariants the data model states** are refused at the database — each refusal names the
//!   constraint or trigger that fired, and the valid row beside it is accepted.
//!
//! # Cohorts
//!
//! Every row is keyed by fresh ULIDs, and a site bucket takes a day drawn from ULID randomness, so
//! tests running in parallel — and rows left by earlier runs — never meet. Nothing here counts rows
//! it did not write.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::too_many_lines,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::collections::BTreeSet;

use ever_now_db::{apply, connect};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_assistant::attempts::{
    AttemptGroupRow, AttemptOutcome, DATA_COLLECTION, DispatchPhase, ModelAttemptRow, Purpose,
};
use ever_now_plugin_assistant::budget::{
    AccountLimitRow, BucketScope, CURRENCY, ReservationStatus, SCALE, SITE_CEILING_MICROS,
    SpendBucketRow, SpendReservationRow,
};
use ever_now_plugin_assistant::conversations::{
    ConversationRow, ConversationStatus, MessageRole, MessageRow, MessageVia,
    RetentionPolicySource, ScopeKind,
};
use ever_now_plugin_assistant::deletion::{DeletionReceiptRow, ReceiptStatus};
use ever_now_plugin_assistant::previews::{
    ActionPreviewRow, BUYER_PAY_PATHS, BuyerPayApplies, CONFIRMATION_SURFACE, HIGHER_RISK_PATHS,
    PreviewStatus, Reversibility, RiskClass, SIDE_EFFECT_CLASS,
};
use ever_now_plugin_assistant::{MIGRATIONS, SCHEMA};
use sqlx::postgres::PgQueryResult;
use sqlx::{PgPool, Row as _};
use time::Date;
use ulid::Ulid;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the assistant's schema \
             is immutable once applied and must not be skipped silently"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    apply(
        &pool,
        &MigrationSet {
            schema: SCHEMA,
            migrations: MIGRATIONS,
        },
    )
    .await
    .expect("assistant migrations");
    Some(pool)
}

fn ulid() -> String {
    Ulid::new().to_string()
}

fn hex(fill: char) -> String {
    std::iter::repeat_n(fill, 64).collect()
}

/// A UTC day no other test and no earlier run will pick: the site bucket is one per day.
fn private_day() -> Date {
    let spread = i32::try_from(Ulid::new().random() % 2_000_000).expect("fits");
    Date::from_julian_day(2_500_000 + spread).expect("a valid day")
}

/// The name of the constraint, index or trigger that refused a write.
#[track_caller]
fn refusal<T>(result: Result<T, sqlx::Error>) -> String {
    match result {
        Ok(_) => panic!("the database accepted a write it must refuse"),
        Err(sqlx::Error::Database(error)) => error
            .constraint()
            .map_or_else(|| error.message().to_owned(), str::to_owned),
        Err(other) => panic!("refused, but not by the database: {other}"),
    }
}

async fn conversation(pool: &PgPool, account: &str) -> String {
    let id = ulid();
    sqlx::query(
        "INSERT INTO p_assistant.conversation (id, scope_kind, scope_id) VALUES ($1, 'account', $2)",
    )
    .bind(&id)
    .bind(account)
    .execute(pool)
    .await
    .expect("a conversation");
    id
}

async fn user_message(pool: &PgPool, conversation: &str, sequence: i64) -> String {
    let id = ulid();
    sqlx::query(
        "INSERT INTO p_assistant.message (id, conversation_id, sequence, role, via, content, content_digest)
         VALUES ($1, $2, $3, 'user', 'text', 'hello', $4)",
    )
    .bind(&id)
    .bind(conversation)
    .bind(sequence)
    .bind(hex('a'))
    .execute(pool)
    .await
    .expect("a message");
    id
}

async fn attempt_group(pool: &PgPool, account: &str) -> String {
    let id = ulid();
    sqlx::query(
        "INSERT INTO p_assistant.attempt_group (id, scope_kind, scope_id) VALUES ($1, 'account', $2)",
    )
    .bind(&id)
    .bind(account)
    .execute(pool)
    .await
    .expect("an attempt group");
    id
}

/// An attempt group written, as a chat turn writes it, with the chat it served.
async fn turn_attempt_group(pool: &PgPool, account: &str, conversation: &str) -> String {
    let id = ulid();
    sqlx::query(
        "INSERT INTO p_assistant.attempt_group (id, scope_kind, scope_id, conversation_id)
         VALUES ($1, 'account', $2, $3)",
    )
    .bind(&id)
    .bind(account)
    .bind(conversation)
    .execute(pool)
    .await
    .expect("an attempt group for a chat turn");
    id
}

async fn insert_attempt(
    pool: &PgPool,
    group: &str,
    ordinal: i32,
    requested_model: &str,
) -> Result<PgQueryResult, sqlx::Error> {
    sqlx::query(
        "INSERT INTO p_assistant.model_attempt
             (id, attempt_group_id, ordinal, routing_policy_version, requested_model,
              data_collection, zero_data_retention)
         VALUES ($1, $2, $3, 'routing-v1', $4, 'deny', true)",
    )
    .bind(ulid())
    .bind(group)
    .bind(ordinal)
    .bind(requested_model)
    .execute(pool)
    .await
}

async fn account_bucket(pool: &PgPool, account: &str, day: Date) -> String {
    let id = ulid();
    sqlx::query(
        "INSERT INTO p_assistant.spend_bucket (id, bucket_scope, account_id, utc_day, cap_micros)
         VALUES ($1, 'account', $2, $3, 1000000)",
    )
    .bind(&id)
    .bind(account)
    .bind(day)
    .execute(pool)
    .await
    .expect("an account bucket");
    id
}

async fn reserve(
    pool: &PgPool,
    group: &str,
    bucket: &str,
    scope: &str,
    day: Date,
) -> Result<PgQueryResult, sqlx::Error> {
    sqlx::query(
        "INSERT INTO p_assistant.spend_reservation
             (id, attempt_group_id, bucket_id, bucket_scope, utc_day, estimated_micros)
         VALUES ($1, $2, $3, $4, $5, 12000)",
    )
    .bind(ulid())
    .bind(group)
    .bind(bucket)
    .bind(scope)
    .bind(day)
    .execute(pool)
    .await
}

/// A preview on `message`, with `changes` and the risk class and quote supplied.
async fn insert_preview(
    pool: &PgPool,
    conversation: &str,
    message: &str,
    changes: serde_json::Value,
    risk: &str,
    with_quote: bool,
) -> Result<PgQueryResult, sqlx::Error> {
    sqlx::query(
        "INSERT INTO p_assistant.action_preview
             (id, scope_kind, scope_id, conversation_id, message_id, action_id, contract_version,
              manifest_digest, input_schema_digest, input_fingerprint_sha256, target_binding_digest,
              policy_version_id, required_capabilities, risk_class, reversibility,
              buyer_pay_quote_ref, buyer_pay_currency, buyer_pay_total_minor, buyer_pay_applies_to,
              changes, impacts, expires_at)
         VALUES ($1, 'account', 'acct', $2, $3, 'listing.update', 1, $4, $5, $6, $7, $8,
                 ARRAY['listing.edit'], $9, 'reversible',
                 $10, CASE WHEN $11 THEN 'USD' END, CASE WHEN $11 THEN 700::bigint END,
                 CASE WHEN $11 THEN 'next_auction' END,
                 $12, '[\"Buyers pay the new floor from the next auction.\"]'::jsonb,
                 now() + interval '15 minutes')",
    )
    .bind(ulid())
    .bind(conversation)
    .bind(message)
    .bind(hex('a'))
    .bind(hex('b'))
    .bind(hex('c'))
    .bind(hex('d'))
    .bind(ulid())
    .bind(risk)
    .bind(with_quote.then(ulid))
    .bind(with_quote)
    .bind(changes)
    .execute(pool)
    .await
}

/// The literals a single-column CHECK on `table.column` accepts, as Postgres itself renders them.
async fn check_literals(pool: &PgPool, table: &str, column: &str) -> BTreeSet<String> {
    let rows = sqlx::query(
        "SELECT pg_get_constraintdef(c.oid) AS def
           FROM pg_constraint c
           JOIN pg_class t ON t.oid = c.conrelid
           JOIN pg_namespace n ON n.oid = t.relnamespace
           JOIN pg_attribute a ON a.attrelid = t.oid AND a.attnum = c.conkey[1]
          WHERE n.nspname = 'p_assistant' AND t.relname = $1 AND a.attname = $2
            AND c.contype = 'c' AND cardinality(c.conkey) = 1",
    )
    .bind(table)
    .bind(column)
    .fetch_all(pool)
    .await
    .expect("constraint definitions");
    let mut literals = BTreeSet::new();
    for row in rows {
        let def: String = row.get("def");
        // `'active'::text` — every quoted segment followed by a text cast is an accepted value.
        let pieces: Vec<&str> = def.split('\'').collect();
        for (index, piece) in pieces.iter().enumerate() {
            if index % 2 == 1
                && pieces
                    .get(index + 1)
                    .is_some_and(|next| next.starts_with("::text"))
            {
                literals.insert((*piece).to_owned());
            }
        }
    }
    literals
}

fn spelled<T: Copy>(all: &[T], as_str: impl Fn(T) -> &'static str) -> BTreeSet<String> {
    all.iter().map(|value| as_str(*value).to_owned()).collect()
}

fn one(value: &str) -> BTreeSet<String> {
    BTreeSet::from([value.to_owned()])
}

#[tokio::test]
async fn every_planned_table_exists_and_no_other() {
    let Some(pool) = pool().await else { return };
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT table_name::text FROM information_schema.tables
          WHERE table_schema = 'p_assistant' ORDER BY 1",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        tables,
        [
            "account_limit",
            "action_preview",
            "attempt_group",
            "conversation",
            "deletion_receipt",
            "message",
            "model_attempt",
            "spend_bucket",
            "spend_reservation",
        ]
    );
    // The migration is recorded under the plugin's own schema, so compiling the plugin out leaves
    // no applied row that the core set would call missing.
    let recorded: Vec<i64> = sqlx::query_scalar(
        "SELECT version FROM ever_now_migrations WHERE schema_name = 'p_assistant' ORDER BY version",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(recorded, [20_260_917_180_000]);
    // A second run over the same database applies nothing and changes nothing.
    let again = apply(
        &pool,
        &MigrationSet {
            schema: SCHEMA,
            migrations: MIGRATIONS,
        },
    )
    .await
    .unwrap();
    assert!(again.applied.is_empty(), "{again:?}");
    assert_eq!(again.skipped, [20_260_917_180_000]);
}

#[tokio::test]
async fn nothing_in_the_schema_is_for_a_guest() {
    let Some(pool) = pool().await else { return };
    let columns_like = |pattern: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, String>(
                "SELECT table_name || '.' || column_name FROM information_schema.columns
                  WHERE table_schema = 'p_assistant' AND column_name ILIKE $1 ORDER BY 1",
            )
            .bind(pattern)
            .fetch_all(&pool)
            .await
            .unwrap()
        }
    };
    let definitions_like = |pattern: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, String>(
                "SELECT c.conname::text FROM pg_constraint c
                   JOIN pg_namespace n ON n.oid = c.connamespace
                  WHERE n.nspname = 'p_assistant' AND pg_get_constraintdef(c.oid) ILIKE $1
                  ORDER BY 1",
            )
            .bind(pattern)
            .fetch_all(&pool)
            .await
            .unwrap()
        }
    };

    // D105: no guest column, and no constraint that admits a guest value.
    assert_eq!(columns_like("%guest%").await, Vec::<String>::new());
    assert_eq!(definitions_like("%guest%").await, Vec::<String>::new());
    assert_eq!(columns_like("%visit%").await, Vec::<String>::new());

    // The controls: the same two queries see the account scope that does exist.
    assert_eq!(
        columns_like("scope_kind").await,
        [
            "action_preview.scope_kind",
            "attempt_group.scope_kind",
            "conversation.scope_kind",
            "deletion_receipt.scope_kind",
        ]
    );
    assert!(
        definitions_like("%'account'%").await.len() >= 4,
        "the constraint query must be able to see a literal it is looking for"
    );
}

#[tokio::test]
async fn no_foreign_key_crosses_the_schema_boundary() {
    let Some(pool) = pool().await else { return };
    let crossing: Vec<String> = sqlx::query_scalar(
        "SELECT c.conname::text FROM pg_constraint c
           JOIN pg_class src ON src.oid = c.conrelid
           JOIN pg_namespace sn ON sn.oid = src.relnamespace
           JOIN pg_class dst ON dst.oid = c.confrelid
           JOIN pg_namespace dn ON dn.oid = dst.relnamespace
          WHERE c.contype = 'f'
            AND ((sn.nspname = 'p_assistant') <> (dn.nspname = 'p_assistant'))
          ORDER BY 1",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        crossing,
        Vec::<String>::new(),
        "a plugin that can be compiled out holds no key into, or out of, another owner's tables"
    );

    // The control: the same catalogue walk finds the keys inside the schema, including the one
    // that makes a conversation's delete take its messages with it.
    let inside: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT src.relname::text, dst.relname::text, c.confdeltype::text FROM pg_constraint c
           JOIN pg_class src ON src.oid = c.conrelid
           JOIN pg_namespace sn ON sn.oid = src.relnamespace
           JOIN pg_class dst ON dst.oid = c.confrelid
          WHERE c.contype = 'f' AND sn.nspname = 'p_assistant'
          ORDER BY 1, 2",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(
        inside.contains(&(
            "message".to_owned(),
            "conversation".to_owned(),
            "c".to_owned()
        )),
        "{inside:?}"
    );
    // D107 / FR112: no key reaches the usage tables from a conversation, directly or through a
    // cascade, so deleting a chat can never remove its usage rows.
    for (from, to, action) in &inside {
        if to == "attempt_group" || to == "spend_bucket" {
            assert_ne!(action, "c", "{from} → {to} must not cascade");
        }
        assert!(
            !(from == "attempt_group" || from == "model_attempt" || from == "spend_reservation")
                || to != "conversation",
            "{from} → {to}"
        );
    }
}

#[tokio::test]
async fn usage_rows_have_no_column_that_could_hold_chat_text() {
    let Some(pool) = pool().await else { return };
    let columns = |table: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, String>(
                "SELECT column_name::text FROM information_schema.columns
                  WHERE table_schema = 'p_assistant' AND table_name = $1 ORDER BY ordinal_position",
            )
            .bind(table)
            .fetch_all(&pool)
            .await
            .unwrap()
        }
    };
    // Pinned exactly: a `prompt`, `response`, `content` or `error` column added here later is a
    // change to what D107 allows, and it has to change this list to land.
    assert_eq!(
        columns("attempt_group").await,
        [
            "id",
            "scope_kind",
            "scope_id",
            "purpose",
            "conversation_id",
            "created_at"
        ]
    );
    assert_eq!(
        columns("model_attempt").await,
        [
            "id",
            "attempt_group_id",
            "ordinal",
            "routing_policy_version",
            "requested_model",
            "served_model",
            "served_provider",
            "served_quantization",
            "data_collection",
            "zero_data_retention",
            "dispatch_phase",
            "outcome",
            "retry_reason",
            "ambiguity_class",
            "provider_attempt_id",
            "input_tokens",
            "output_tokens",
            "reasoning_tokens",
            "cost_micros",
            "currency",
            "scale",
            "latency_ms",
            "started_at",
            "ended_at",
        ]
    );
    // The control: the table that IS meant to keep the chat has a column for it.
    assert!(columns("message").await.contains(&"content".to_owned()));

    // The identifier columns cannot carry a sentence either.
    let group = attempt_group(&pool, "acct-text").await;
    for (column, value) in [
        ("retry_reason", "provider said: the user asked about rust"),
        ("ambiguity_class", "Timeout After Send"),
    ] {
        let refused = refusal(
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "INSERT INTO p_assistant.model_attempt
                     (id, attempt_group_id, ordinal, routing_policy_version, requested_model,
                      data_collection, zero_data_retention, {column})
                 VALUES ($1, $2, 1, 'routing-v1', 'deepseek/deepseek-v4.1-flash', 'deny', true, $3)"
            )))
            .bind(ulid())
            .bind(&group)
            .bind(value)
            .execute(&pool)
            .await,
        );
        assert_eq!(refused, format!("model_attempt_{column}_check"));
    }
    sqlx::query(
        "INSERT INTO p_assistant.model_attempt
             (id, attempt_group_id, ordinal, routing_policy_version, requested_model,
              data_collection, zero_data_retention, retry_reason, ambiguity_class)
         VALUES ($1, $2, 1, 'routing-v1', 'deepseek/deepseek-v4.1-flash', 'deny', true,
                 'rate_limited', 'timeout_after_send')",
    )
    .bind(ulid())
    .bind(&group)
    .execute(&pool)
    .await
    .expect("identifiers are accepted");
}

#[tokio::test]
async fn deleting_a_conversation_takes_its_chat_and_keeps_its_usage() {
    let Some(pool) = pool().await else { return };
    let account = format!("acct-{}", ulid());
    let conversation = conversation(&pool, &account).await;
    let message = user_message(&pool, &conversation, 1).await;
    let group = turn_attempt_group(&pool, &account, &conversation).await;
    sqlx::query(
        "INSERT INTO p_assistant.message
             (id, conversation_id, sequence, role, via, content, content_digest,
              prompt_policy_version, attempt_group_id)
         VALUES ($1, $2, 2, 'assistant', 'text', 'an answer', $3, 'prompt-v1', $4)",
    )
    .bind(ulid())
    .bind(&conversation)
    .bind(hex('b'))
    .bind(&group)
    .execute(&pool)
    .await
    .unwrap();
    insert_attempt(&pool, &group, 1, "deepseek/deepseek-v4.1-flash")
        .await
        .unwrap();
    // A turn that failed: an attempt group and its attempt, and no assistant message that could
    // ever lead back to them.
    let failed = turn_attempt_group(&pool, &account, &conversation).await;
    insert_attempt(&pool, &failed, 1, "deepseek/deepseek-v4.1-flash")
        .await
        .unwrap();
    let day = private_day();
    let bucket = account_bucket(&pool, &account, day).await;
    reserve(&pool, &group, &bucket, "account", day)
        .await
        .unwrap();
    insert_preview(
        &pool,
        &conversation,
        &message,
        serde_json::json!([{ "path": "/bio", "before": "a", "after": "b" }]),
        "normal",
        false,
    )
    .await
    .unwrap();

    let counts = || {
        let pool = pool.clone();
        let (conversation, group, bucket) = (conversation.clone(), group.clone(), bucket.clone());
        async move {
            let row = sqlx::query(
                "SELECT
                   (SELECT count(*) FROM p_assistant.message WHERE conversation_id = $1) AS messages,
                   (SELECT count(*) FROM p_assistant.action_preview WHERE conversation_id = $1) AS previews,
                   (SELECT count(*) FROM p_assistant.attempt_group WHERE id = $2) AS groups,
                   (SELECT count(*) FROM p_assistant.model_attempt WHERE attempt_group_id = $2) AS attempts,
                   (SELECT count(*) FROM p_assistant.spend_reservation WHERE bucket_id = $3) AS reservations",
            )
            .bind(&conversation)
            .bind(&group)
            .bind(&bucket)
            .fetch_one(&pool)
            .await
            .unwrap();
            [
                row.get::<i64, _>("messages"),
                row.get("previews"),
                row.get("groups"),
                row.get("attempts"),
                row.get("reservations"),
            ]
        }
    };
    // The control: every row is there before the delete, so the absences after it mean something.
    assert_eq!(counts().await, [2, 1, 1, 1, 1]);

    sqlx::query("DELETE FROM p_assistant.conversation WHERE id = $1")
        .bind(&conversation)
        .execute(&pool)
        .await
        .unwrap();

    // The chat goes; the usage and the spend stay (D107 "What this does NOT decide", FR112).
    assert_eq!(counts().await, [0, 0, 1, 1, 1]);

    // And they can still be found from the deleted chat's id alone — the answered turn's usage and
    // the failed turn's, which no message ever pointed at. Whether a delete should also remove them
    // is an open question; this is what keeps "yes" possible for a chat purged before the
    // ruling, instead of the schema answering "no" for it.
    let usage_of_the_deleted_chat: Vec<(String, i64)> = sqlx::query_as(
        "SELECT g.id, count(a.id)
           FROM p_assistant.attempt_group g
           LEFT JOIN p_assistant.model_attempt a ON a.attempt_group_id = g.id
          WHERE g.conversation_id = $1
          GROUP BY g.id
          ORDER BY g.id",
    )
    .bind(&conversation)
    .fetch_all(&pool)
    .await
    .unwrap();
    let mut expected = vec![(group.clone(), 1), (failed, 1)];
    expected.sort();
    assert_eq!(usage_of_the_deleted_chat, expected);
    // The control: another chat's id finds none of it, so the lookup is by chat and not by account.
    let other_chat: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM p_assistant.attempt_group WHERE conversation_id = $1",
    )
    .bind(ulid())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(other_chat, 0);
}

#[tokio::test]
async fn every_rust_spelling_is_the_schemas_spelling() {
    let Some(pool) = pool().await else { return };
    let cases: Vec<(&str, &str, BTreeSet<String>)> = vec![
        (
            "conversation",
            "scope_kind",
            spelled(ScopeKind::ALL, ScopeKind::as_str),
        ),
        (
            "conversation",
            "status",
            spelled(ConversationStatus::ALL, ConversationStatus::as_str),
        ),
        (
            "conversation",
            "retention_policy_source",
            spelled(RetentionPolicySource::ALL, RetentionPolicySource::as_str),
        ),
        (
            "message",
            "role",
            spelled(MessageRole::ALL, MessageRole::as_str),
        ),
        (
            "message",
            "via",
            spelled(MessageVia::ALL, MessageVia::as_str),
        ),
        (
            "deletion_receipt",
            "scope_kind",
            spelled(ScopeKind::ALL, ScopeKind::as_str),
        ),
        (
            "deletion_receipt",
            "status",
            spelled(ReceiptStatus::ALL, ReceiptStatus::as_str),
        ),
        (
            "deletion_receipt",
            "retention_policy_source",
            spelled(RetentionPolicySource::ALL, RetentionPolicySource::as_str),
        ),
        (
            "attempt_group",
            "scope_kind",
            spelled(ScopeKind::ALL, ScopeKind::as_str),
        ),
        (
            "attempt_group",
            "purpose",
            spelled(Purpose::ALL, Purpose::as_str),
        ),
        (
            "model_attempt",
            "dispatch_phase",
            spelled(DispatchPhase::ALL, DispatchPhase::as_str),
        ),
        (
            "model_attempt",
            "outcome",
            spelled(AttemptOutcome::ALL, AttemptOutcome::as_str),
        ),
        ("model_attempt", "data_collection", one(DATA_COLLECTION)),
        ("model_attempt", "currency", one(CURRENCY)),
        ("model_attempt", "scale", one(SCALE)),
        (
            "spend_bucket",
            "purpose",
            spelled(Purpose::ALL, Purpose::as_str),
        ),
        (
            "spend_bucket",
            "bucket_scope",
            spelled(BucketScope::ALL, BucketScope::as_str),
        ),
        ("spend_bucket", "currency", one(CURRENCY)),
        ("spend_bucket", "scale", one(SCALE)),
        (
            "account_limit",
            "purpose",
            spelled(Purpose::ALL, Purpose::as_str),
        ),
        ("account_limit", "currency", one(CURRENCY)),
        (
            "spend_reservation",
            "purpose",
            spelled(Purpose::ALL, Purpose::as_str),
        ),
        (
            "spend_reservation",
            "bucket_scope",
            spelled(BucketScope::ALL, BucketScope::as_str),
        ),
        (
            "spend_reservation",
            "status",
            spelled(ReservationStatus::ALL, ReservationStatus::as_str),
        ),
        (
            "spend_reservation",
            "dispatch_phase",
            spelled(DispatchPhase::ALL, DispatchPhase::as_str),
        ),
        ("spend_reservation", "currency", one(CURRENCY)),
        ("spend_reservation", "scale", one(SCALE)),
        (
            "action_preview",
            "scope_kind",
            spelled(ScopeKind::ALL, ScopeKind::as_str),
        ),
        (
            "action_preview",
            "side_effect_class",
            one(SIDE_EFFECT_CLASS),
        ),
        (
            "action_preview",
            "risk_class",
            spelled(RiskClass::ALL, RiskClass::as_str),
        ),
        (
            "action_preview",
            "reversibility",
            spelled(Reversibility::ALL, Reversibility::as_str),
        ),
        (
            "action_preview",
            "buyer_pay_applies_to",
            spelled(BuyerPayApplies::ALL, BuyerPayApplies::as_str),
        ),
        (
            "action_preview",
            "confirmation_surface",
            one(CONFIRMATION_SURFACE),
        ),
        (
            "action_preview",
            "status",
            spelled(PreviewStatus::ALL, PreviewStatus::as_str),
        ),
    ];
    for (table, column, rust) in cases {
        let schema = check_literals(&pool, table, column).await;
        assert!(
            !schema.is_empty(),
            "{table}.{column}: no CHECK literal was read at all"
        );
        assert_eq!(schema, rust, "{table}.{column}");
    }

    // The control for the reader itself: a column whose CHECK is a length bound, not a closed set,
    // yields no literal — so an equal pair above is two lists agreeing, not a parser echoing.
    assert!(
        check_literals(&pool, "conversation", "title")
            .await
            .is_empty()
    );

    // And the CHECKs bite at runtime, not only in the catalogue.
    let conversation = conversation(&pool, "acct-spelling").await;
    let refused = refusal(
        sqlx::query("UPDATE p_assistant.conversation SET status = 'Active' WHERE id = $1")
            .bind(&conversation)
            .execute(&pool)
            .await,
    );
    assert_eq!(refused, "conversation_status_check");
    let refused = refusal(
        sqlx::query(
            "INSERT INTO p_assistant.conversation (id, scope_kind, scope_id)
             VALUES ($1, 'assistant_guest', 'visitor')",
        )
        .bind(ulid())
        .execute(&pool)
        .await,
    );
    assert_eq!(refused, "conversation_scope_kind_check");
}

#[tokio::test]
async fn the_rust_row_types_read_every_table() {
    let Some(pool) = pool().await else { return };
    let account = format!("acct-{}", ulid());

    // A conversation with history, a receipt, and one of each other row, all read back.
    let receipt = ulid();
    let conversation_id = ulid();
    sqlx::query(
        "INSERT INTO p_assistant.deletion_receipt
             (id, scope_kind, scope_id, conversation_id, audit_id,
              retention_policy_source, retention_policy_version, retention_policy_digest)
         VALUES ($1, 'account', $2, $3, $4, 'feature012', 'conversation-retention-v1', $5)",
    )
    .bind(&receipt)
    .bind(&account)
    .bind(&conversation_id)
    .bind(ulid())
    .bind(hex('e'))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO p_assistant.conversation
             (id, scope_kind, scope_id, title, history_available,
              retention_policy_source, retention_policy_version, retention_policy_digest)
         VALUES ($1, 'account', $2, 'Compare Rust consultants', true,
                 'feature012', 'conversation-retention-v1', $3)",
    )
    .bind(&conversation_id)
    .bind(&account)
    .bind(hex('e'))
    .execute(&pool)
    .await
    .unwrap();
    let group = turn_attempt_group(&pool, &account, &conversation_id).await;
    let message_id = ulid();
    sqlx::query(
        "INSERT INTO p_assistant.message
             (id, conversation_id, sequence, role, via, content, content_digest,
              client_idempotency_key, attachment_ids)
         VALUES ($1, $2, 1, 'user', 'text', 'update my bio from this CV', $3,
                 'client-key-0000000001', ARRAY['01K4D3H2F9Q7A6M5N4P3R2S1T1', '01K4D3H2F9Q7A6M5N4P3R2S1T2'])",
    )
    .bind(&message_id)
    .bind(&conversation_id)
    .bind(hex('a'))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO p_assistant.model_attempt
             (id, attempt_group_id, ordinal, routing_policy_version, requested_model,
              served_model, served_provider, served_quantization, data_collection,
              zero_data_retention, dispatch_phase, outcome, provider_attempt_id,
              input_tokens, output_tokens, reasoning_tokens, cost_micros, latency_ms, ended_at)
         VALUES ($1, $2, 1, 'routing-v1', 'deepseek/deepseek-v4.1-flash',
                 'deepseek/deepseek-v4.1-flash-20260910', 'Parasail', 'fp8', 'deny', true,
                 'usage_reconciled', 'succeeded', 'gen-42', 120, 40, 12, 900, 812, now())",
    )
    .bind(ulid())
    .bind(&group)
    .execute(&pool)
    .await
    .unwrap();
    let day = private_day();
    let bucket = account_bucket(&pool, &account, day).await;
    sqlx::query(
        "INSERT INTO p_assistant.spend_reservation
             (id, attempt_group_id, bucket_id, bucket_scope, utc_day, estimated_micros,
              actual_micros, released_micros, status, dispatch_phase, provider_attempt_id)
         VALUES ($1, $2, $3, 'account', $4, 12000, 9300, 2700, 'closed', 'usage_reconciled', 'gen-42')",
    )
    .bind(ulid())
    .bind(&group)
    .bind(&bucket)
    .bind(day)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO p_assistant.account_limit (account_id, daily_cap_micros) VALUES ($1, 2000000)",
    )
    .bind(&account)
    .execute(&pool)
    .await
    .unwrap();
    insert_preview(
        &pool,
        &conversation_id,
        &message_id,
        serde_json::json!([{ "path": "/floor_minor", "before": 500, "after": 700 }]),
        "higher",
        true,
    )
    .await
    .unwrap();

    let conversation = ConversationRow::decode(
        &sqlx::query("SELECT * FROM p_assistant.conversation WHERE id = $1")
            .bind(&conversation_id)
            .fetch_one(&pool)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(conversation.status, ConversationStatus::Active);
    assert!(conversation.history_available);
    assert_eq!(
        conversation
            .retention_policy
            .as_ref()
            .map(|policy| policy.source),
        Some(RetentionPolicySource::Feature012)
    );
    assert_eq!(conversation.next_sequence, 1);
    // D107: the row's Debug never prints the title.
    assert!(!format!("{conversation:?}").contains("Rust consultants"));
    // A row the database holds passes the check a writer runs before sending one (src/checks.rs).
    conversation
        .check()
        .expect("a stored conversation passes its own check");

    let message = MessageRow::decode(
        &sqlx::query("SELECT * FROM p_assistant.message WHERE id = $1")
            .bind(&message_id)
            .fetch_one(&pool)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(message.role, MessageRole::User);
    assert_eq!(
        message.attachment_ids,
        ["01K4D3H2F9Q7A6M5N4P3R2S1T1", "01K4D3H2F9Q7A6M5N4P3R2S1T2"]
    );
    // The words of the body, not just "CV": the Debug prints the row's random ULIDs, and
    // Crockford base32 has both C and V, so a few runs in a hundred failed on an id.
    assert!(!format!("{message:?}").contains("this CV"));
    message
        .check()
        .expect("a stored message passes its own check");

    let group_row = AttemptGroupRow::decode(
        &sqlx::query("SELECT * FROM p_assistant.attempt_group WHERE id = $1")
            .bind(&group)
            .fetch_one(&pool)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(group_row.purpose, Purpose::Assistant);
    assert_eq!(
        group_row.conversation_id.as_deref(),
        Some(conversation_id.as_str())
    );
    let attempt = ModelAttemptRow::decode(
        &sqlx::query("SELECT * FROM p_assistant.model_attempt WHERE attempt_group_id = $1")
            .bind(&group)
            .fetch_one(&pool)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(attempt.outcome, AttemptOutcome::Succeeded);
    assert_eq!(attempt.served_provider.as_deref(), Some("Parasail"));
    assert_eq!(attempt.reasoning_tokens, Some(12));

    let bucket_row = SpendBucketRow::decode(
        &sqlx::query("SELECT * FROM p_assistant.spend_bucket WHERE id = $1")
            .bind(&bucket)
            .fetch_one(&pool)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(bucket_row.bucket_scope, BucketScope::Account);
    assert_eq!(bucket_row.utc_day, day);
    let reservation = SpendReservationRow::decode(
        &sqlx::query("SELECT * FROM p_assistant.spend_reservation WHERE bucket_id = $1")
            .bind(&bucket)
            .fetch_one(&pool)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(reservation.status, ReservationStatus::Closed);
    assert_eq!(reservation.actual_micros, Some(9300));
    assert_eq!(reservation.lease, None);
    let limit = AccountLimitRow::decode(
        &sqlx::query("SELECT * FROM p_assistant.account_limit WHERE account_id = $1")
            .bind(&account)
            .fetch_one(&pool)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(limit.daily_cap_micros, 2_000_000);

    let preview = ActionPreviewRow::decode(
        &sqlx::query("SELECT * FROM p_assistant.action_preview WHERE conversation_id = $1")
            .bind(&conversation_id)
            .fetch_one(&pool)
            .await
            .unwrap(),
    )
    .unwrap();
    preview
        .check()
        .expect("a stored preview passes its own check");
    assert_eq!(preview.risk_class, RiskClass::Higher);
    assert_eq!(
        preview
            .buyer_pay_quote
            .as_ref()
            .map(|quote| quote.applies_to),
        Some(BuyerPayApplies::NextAuction)
    );
    assert_eq!(preview.changes[0]["after"], 700);
    assert!(!format!("{preview:?}").contains("floor_minor"));

    let receipt_row = DeletionReceiptRow::decode(
        &sqlx::query("SELECT * FROM p_assistant.deletion_receipt WHERE id = $1")
            .bind(&receipt)
            .fetch_one(&pool)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(receipt_row.status, ReceiptStatus::Pending);
    assert_eq!(receipt_row.conversation_id, conversation_id);
}

#[tokio::test]
async fn history_cannot_be_kept_without_a_retention_policy() {
    let Some(pool) = pool().await else { return };
    let insert = |history: bool, source: Option<&'static str>, digest: Option<String>| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "INSERT INTO p_assistant.conversation
                     (id, scope_kind, scope_id, history_available,
                      retention_policy_source, retention_policy_version, retention_policy_digest)
                 VALUES ($1, 'account', 'acct-history', $2, $3, $4, $5)",
            )
            .bind(ulid())
            .bind(history)
            .bind(source)
            .bind(source.map(|_| "conversation-retention-v1"))
            .bind(digest)
            .execute(&pool)
            .await
        }
    };
    // FR031 and D107 "History still cannot ship": no history without the policy OG021-03 names.
    assert_eq!(
        refusal(insert(true, None, None).await),
        "conversation_history_needs_policy"
    );
    assert_eq!(
        refusal(insert(false, Some("feature012"), Some(hex('e'))).await),
        "conversation_history_needs_policy"
    );
    assert_eq!(
        refusal(insert(true, Some("feature012"), None).await),
        "conversation_policy_whole"
    );
    // Only the Feature 012 shape: a D107-anchored source is proposal P-021-01's, not this schema's.
    assert_eq!(
        refusal(insert(true, Some("d107"), Some(hex('e'))).await),
        "conversation_retention_policy_source_check"
    );
    // The controls: the current-session default and a conversation with a whole policy.
    insert(false, None, None).await.unwrap();
    insert(true, Some("feature012"), Some(hex('e')))
        .await
        .unwrap();
}

#[tokio::test]
async fn a_conversation_keeps_its_scope_and_a_delete_is_never_undone() {
    let Some(pool) = pool().await else { return };
    let conversation = conversation(&pool, "acct-owner").await;
    let run = |sql: &'static str| {
        let pool = pool.clone();
        let conversation = conversation.clone();
        async move { sqlx::query(sql).bind(&conversation).execute(&pool).await }
    };

    let refused = refusal(
        run("UPDATE p_assistant.conversation SET scope_id = 'acct-thief' WHERE id = $1").await,
    );
    assert!(refused.contains("never changes scope"), "{refused}");
    let refused =
        refusal(run("UPDATE p_assistant.conversation SET next_sequence = 0 WHERE id = $1").await);
    assert!(refused.contains("next_sequence"), "{refused}");
    // The control: the columns that are meant to move, move.
    run("UPDATE p_assistant.conversation SET title = 'Renamed', next_sequence = 3, updated_at = now() WHERE id = $1")
        .await
        .unwrap();

    // Deleting needs its timestamp and its receipt.
    assert_eq!(
        refusal(run("UPDATE p_assistant.conversation SET status = 'deleting' WHERE id = $1").await),
        "conversation_deleted_at_matches_status"
    );
    let receipt = ulid();
    sqlx::query(
        "INSERT INTO p_assistant.deletion_receipt (id, scope_kind, scope_id, conversation_id, audit_id)
         VALUES ($1, 'account', 'acct-owner', $2, $3)",
    )
    .bind(&receipt)
    .bind(&conversation)
    .bind(ulid())
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE p_assistant.conversation
            SET status = 'deleting', deleted_at = now(), deletion_receipt_id = $2
          WHERE id = $1",
    )
    .bind(&conversation)
    .bind(&receipt)
    .execute(&pool)
    .await
    .unwrap();

    // Hidden at once means hidden for good.
    let refused =
        refusal(run("UPDATE p_assistant.conversation SET status = 'active', deleted_at = NULL, deletion_receipt_id = NULL WHERE id = $1").await);
    assert!(refused.contains("cannot come back"), "{refused}");
    // `deleted` keeps no title: the account's own words go with the purge.
    assert_eq!(
        refusal(run("UPDATE p_assistant.conversation SET status = 'deleted' WHERE id = $1").await),
        "conversation_deleted_keeps_no_title"
    );
    run("UPDATE p_assistant.conversation SET status = 'deleted', title = NULL WHERE id = $1")
        .await
        .unwrap();
    let refused = refusal(
        run("UPDATE p_assistant.conversation SET status = 'archived', deleted_at = NULL, deletion_receipt_id = NULL WHERE id = $1").await,
    );
    assert!(refused.contains("deleted is terminal"), "{refused}");

    // One receipt per conversation.
    assert_eq!(
        refusal(
            sqlx::query(
                "INSERT INTO p_assistant.deletion_receipt (id, scope_kind, scope_id, conversation_id, audit_id)
                 VALUES ($1, 'account', 'acct-owner', $2, $3)",
            )
            .bind(ulid())
            .bind(&conversation)
            .bind(ulid())
            .execute(&pool)
            .await
        ),
        "deletion_receipt_conversation_id_key"
    );
    assert_eq!(
        refusal(
            sqlx::query(
                "UPDATE p_assistant.deletion_receipt SET status = 'completed' WHERE id = $1"
            )
            .bind(&receipt)
            .execute(&pool)
            .await
        ),
        "deletion_receipt_completed_at"
    );
    sqlx::query(
        "UPDATE p_assistant.deletion_receipt SET status = 'completed', completed_at = now() WHERE id = $1",
    )
    .bind(&receipt)
    .execute(&pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn messages_are_append_only_bounded_and_idempotent() {
    let Some(pool) = pool().await else { return };
    let conversation = conversation(&pool, "acct-messages").await;
    let other = conversation_for_control(&pool).await;
    let first = user_message(&pool, &conversation, 1).await;

    assert_eq!(
        refusal(
            sqlx::query(
                "INSERT INTO p_assistant.message (id, conversation_id, sequence, role, via, content, content_digest)
                 VALUES ($1, $2, 1, 'user', 'text', 'again', $3)",
            )
            .bind(ulid())
            .bind(&conversation)
            .bind(hex('a'))
            .execute(&pool)
            .await
        ),
        "message_sequence_unique"
    );

    let refused = refusal(
        sqlx::query("UPDATE p_assistant.message SET content = 'rewritten' WHERE id = $1")
            .bind(&first)
            .execute(&pool)
            .await,
    );
    assert!(refused.contains("append-only"), "{refused}");

    let send = |conversation: String,
                sequence: i64,
                role: &'static str,
                via: &'static str,
                content: String,
                key: Option<&'static str>,
                attachments: Vec<String>,
                prompt: Option<&'static str>| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "INSERT INTO p_assistant.message
                     (id, conversation_id, sequence, role, via, content, content_digest,
                      client_idempotency_key, attachment_ids, prompt_policy_version)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
            )
            .bind(ulid())
            .bind(conversation)
            .bind(sequence)
            .bind(role)
            .bind(via)
            .bind(content)
            .bind(hex('a'))
            .bind(key)
            .bind(attachments)
            .bind(prompt)
            .execute(&pool)
            .await
        }
    };
    let ids = |n: usize| (0..n).map(|_| ulid()).collect::<Vec<_>>();
    let key = Some("same-key-0000000001");

    send(
        conversation.clone(),
        2,
        "user",
        "text",
        "one".into(),
        key,
        vec![],
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        refusal(
            send(
                conversation.clone(),
                3,
                "user",
                "text",
                "two".into(),
                key,
                vec![],
                None
            )
            .await
        ),
        "message_idempotency"
    );
    // The control: the same key in another conversation is a different send.
    send(
        other.clone(),
        1,
        "user",
        "text",
        "one".into(),
        key,
        vec![],
        None,
    )
    .await
    .unwrap();

    // D109 / P-021-15: four upload ids at most, and only on a person's message.
    assert_eq!(
        refusal(
            send(
                conversation.clone(),
                4,
                "user",
                "text",
                "cv".into(),
                None,
                ids(5),
                None
            )
            .await
        ),
        "message_attachments_bounded"
    );
    send(
        conversation.clone(),
        4,
        "user",
        "text",
        "cv".into(),
        None,
        ids(4),
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        refusal(
            send(
                conversation.clone(),
                5,
                "assistant",
                "deterministic",
                "x".into(),
                None,
                ids(1),
                None
            )
            .await
        ),
        "message_attachments_are_user_only"
    );
    // The protocol's `attachment_ids` items: opaque ids, each once. The four distinct ids above are
    // the control.
    let twice = ulid();
    for (label, attachments) in [
        ("a repeated id", vec![twice.clone(), twice]),
        ("not an opaque id", vec!["../../etc/passwd".to_owned()]),
        ("a lowercase id", vec![ulid().to_lowercase()]),
    ] {
        assert_eq!(
            refusal(
                send(
                    conversation.clone(),
                    5,
                    "user",
                    "text",
                    "cv".into(),
                    None,
                    attachments,
                    None
                )
                .await
            ),
            "message_attachments_are_upload_ids",
            "{label}"
        );
    }

    // The protocol's bound on a person's message.
    assert_eq!(
        refusal(
            send(
                conversation.clone(),
                5,
                "user",
                "text",
                "x".repeat(20_001),
                None,
                vec![],
                None
            )
            .await
        ),
        "message_user_content_bounded"
    );
    send(
        conversation.clone(),
        5,
        "user",
        "text",
        "x".repeat(20_000),
        None,
        vec![],
        None,
    )
    .await
    .unwrap();

    // A model answer names the prompt policy that produced it; a deterministic one has none.
    assert_eq!(
        refusal(
            send(
                conversation.clone(),
                6,
                "assistant",
                "text",
                "hi".into(),
                None,
                vec![],
                None
            )
            .await
        ),
        "message_model_output_names_its_prompt"
    );
    send(
        conversation.clone(),
        6,
        "assistant",
        "text",
        "hi".into(),
        None,
        vec![],
        Some("prompt-v1"),
    )
    .await
    .unwrap();
    send(
        conversation.clone(),
        7,
        "assistant",
        "deterministic",
        "see /search".into(),
        None,
        vec![],
        None,
    )
    .await
    .unwrap();

    // Purging is not editing: a message can be deleted.
    sqlx::query("DELETE FROM p_assistant.message WHERE id = $1")
        .bind(&first)
        .execute(&pool)
        .await
        .unwrap();
}

async fn conversation_for_control(pool: &PgPool) -> String {
    conversation(pool, "acct-messages").await
}

#[tokio::test]
async fn a_model_attempt_records_only_zero_retention_calls_to_pinned_models() {
    let Some(pool) = pool().await else { return };
    let group = attempt_group(&pool, "acct-attempts").await;

    // D104: a moving alias is not a pinned model.
    assert_eq!(
        refusal(insert_attempt(&pool, &group, 1, "~deepseek/deepseek-flash-latest").await),
        "model_attempt_requested_model_check"
    );
    insert_attempt(&pool, &group, 1, "deepseek/deepseek-v4.1-flash")
        .await
        .unwrap();
    assert_eq!(
        refusal(insert_attempt(&pool, &group, 1, "openai/gpt-5.6-luna").await),
        "model_attempt_ordered"
    );
    insert_attempt(&pool, &group, 2, "openai/gpt-5.6-luna")
        .await
        .unwrap();

    let with = |set: &'static str| {
        let pool = pool.clone();
        let group = group.clone();
        async move {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "INSERT INTO p_assistant.model_attempt
                     (id, attempt_group_id, ordinal, routing_policy_version, requested_model,
                      data_collection, zero_data_retention, outcome, served_model, ended_at)
                 VALUES ($1, $2, 3, 'routing-v1', 'deepseek/deepseek-v4.1-flash', {set})"
            )))
            .bind(ulid())
            .bind(&group)
            .execute(&pool)
            .await
        }
    };
    // D107 item 3: a call without the retention filters is not an assistant call.
    assert_eq!(
        refusal(with("'allow', true, 'pending', NULL, NULL").await),
        "model_attempt_data_collection_check"
    );
    assert_eq!(
        refusal(with("'deny', false, 'pending', NULL, NULL").await),
        "model_attempt_zero_data_retention_check"
    );
    // D104 constraint 1: a success records what served it; a settled attempt records its end.
    assert_eq!(
        refusal(with("'deny', true, 'succeeded', NULL, now()").await),
        "model_attempt_success_names_served_model"
    );
    assert_eq!(
        refusal(with("'deny', true, 'empty_completion', NULL, NULL").await),
        "model_attempt_settled_has_ended"
    );
    // The control: an empty completion, ended, is a failure the schema can record.
    with("'deny', true, 'empty_completion', NULL, now()")
        .await
        .unwrap();
}

#[tokio::test]
async fn spend_is_usd_micros_under_the_ceiling_on_the_bucket_it_was_taken_from() {
    let Some(pool) = pool().await else { return };
    let account = format!("acct-{}", ulid());
    let day = private_day();

    let site =
        |cap: i64, currency: &'static str, account: Option<String>, purpose: &'static str| {
            let pool = pool.clone();
            async move {
                let id = ulid();
                sqlx::query(
                    "INSERT INTO p_assistant.spend_bucket
                     (id, purpose, bucket_scope, account_id, utc_day, currency, cap_micros)
                 VALUES ($1, $2, 'site', $3, $4, $5, $6)",
                )
                .bind(&id)
                .bind(purpose)
                .bind(account)
                .bind(day)
                .bind(currency)
                .bind(cap)
                .execute(&pool)
                .await
                .map(|_| id)
            }
        };

    // D106: USD 50 is the ceiling, and only USD, and only the assistant's purpose.
    assert_eq!(
        refusal(site(SITE_CEILING_MICROS + 1, "USD", None, "assistant").await),
        "spend_bucket_cap_micros_check"
    );
    assert_eq!(
        refusal(site(0, "USD", None, "assistant").await),
        "spend_bucket_cap_micros_check"
    );
    assert_eq!(
        refusal(site(1_000_000, "EUR", None, "assistant").await),
        "spend_bucket_currency_check"
    );
    assert_eq!(
        refusal(site(1_000_000, "USD", None, "moderation").await),
        "spend_bucket_purpose_check"
    );
    assert_eq!(
        refusal(site(1_000_000, "USD", Some(account.clone()), "assistant").await),
        "spend_bucket_scope_names_account"
    );
    let site_bucket = site(SITE_CEILING_MICROS, "USD", None, "assistant")
        .await
        .unwrap();
    // One site bucket per day — the NULL account does not make a second one distinct.
    assert_eq!(
        refusal(site(1_000_000, "USD", None, "assistant").await),
        "spend_bucket_one_per_day"
    );

    // Account limits sit under the same ceiling.
    assert_eq!(
        refusal(
            sqlx::query("INSERT INTO p_assistant.account_limit (account_id, daily_cap_micros) VALUES ($1, $2)")
                .bind(&account)
                .bind(SITE_CEILING_MICROS + 1)
                .execute(&pool)
                .await
        ),
        "account_limit_daily_cap_micros_check"
    );
    sqlx::query(
        "INSERT INTO p_assistant.account_limit (account_id, daily_cap_micros) VALUES ($1, $2)",
    )
    .bind(&account)
    .bind(SITE_CEILING_MICROS)
    .execute(&pool)
    .await
    .unwrap();

    // A reservation counts against the bucket's own scope and day, once per request.
    let group = attempt_group(&pool, &account).await;
    let account_bucket = account_bucket(&pool, &account, day).await;
    let next_day = day.next_day().expect("a next day");
    assert_eq!(
        refusal(reserve(&pool, &group, &site_bucket, "site", next_day).await),
        "spend_reservation_bucket"
    );
    assert_eq!(
        refusal(reserve(&pool, &group, &site_bucket, "account", day).await),
        "spend_reservation_bucket"
    );
    reserve(&pool, &group, &site_bucket, "site", day)
        .await
        .unwrap();
    reserve(&pool, &group, &account_bucket, "account", day)
        .await
        .unwrap();
    assert_eq!(
        refusal(reserve(&pool, &group, &account_bucket, "account", day).await),
        "spend_reservation_once_per_bucket"
    );

    let reservation: String = sqlx::query_scalar(
        "SELECT id FROM p_assistant.spend_reservation WHERE attempt_group_id = $1 AND bucket_id = $2",
    )
    .bind(&group)
    .bind(&site_bucket)
    .fetch_one(&pool)
    .await
    .unwrap();
    let update = |set: &'static str| {
        let pool = pool.clone();
        let reservation = reservation.clone();
        async move {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "UPDATE p_assistant.spend_reservation SET {set}, updated_at = now() WHERE id = $1"
            )))
            .bind(&reservation)
            .execute(&pool)
            .await
        }
    };

    // Late usage lands on the day the reservation was taken (D106 constraint 2).
    let refused = refusal(update("utc_day = utc_day + 1").await);
    assert!(refused.contains("fixed when it is taken"), "{refused}");
    let refused = refusal(update("estimated_micros = 1").await);
    assert!(refused.contains("fixed when it is taken"), "{refused}");
    assert_eq!(
        refusal(update("lease_owner_id = '01K4D3H2F9Q7A6M5N4P3R2S1TV'").await),
        "spend_reservation_lease_whole"
    );
    assert_eq!(
        refusal(update("status = 'provider_ambiguous'").await),
        "spend_reservation_ambiguity_is_leased"
    );
    assert_eq!(
        refusal(update("status = 'closed', actual_micros = 9300").await),
        "spend_reservation_closed_is_reconciled"
    );
    assert_eq!(
        refusal(update("status = 'cancelled', actual_micros = 5").await),
        "spend_reservation_cancelled_before_send"
    );
    update(
        "status = 'closed', dispatch_phase = 'usage_reconciled', actual_micros = 9300, released_micros = 2700",
    )
    .await
    .unwrap();
    let refused = refusal(update("status = 'reserved'").await);
    assert!(refused.contains("stays closed"), "{refused}");
}

#[tokio::test]
async fn a_preview_carries_the_risk_and_the_quote_its_fields_require() {
    let Some(pool) = pool().await else { return };
    let conversation = conversation(&pool, "acct").await;
    let message = user_message(&pool, &conversation, 1).await;
    let change = |path: &str| serde_json::json!([{ "path": path, "before": 1, "after": 2 }]);

    // D108 items 3 and 4: each of these fields, at normal risk, is refused — even with a quote, so
    // the refusal is the risk class and not the missing quote.
    for path in HIGHER_RISK_PATHS {
        assert_eq!(
            refusal(
                insert_preview(&pool, &conversation, &message, change(path), "normal", true).await
            ),
            "action_preview_higher_risk_fields",
            "{path}"
        );
    }
    // D108 item 3: a floor or paid-after-work change without the buyer-pay quote is refused.
    for path in BUYER_PAY_PATHS {
        assert_eq!(
            refusal(
                insert_preview(
                    &pool,
                    &conversation,
                    &message,
                    change(path),
                    "higher",
                    false
                )
                .await
            ),
            "action_preview_floor_carries_quote",
            "{path}"
        );
    }
    // The controls: access details need no quote, and a bio change is normal risk.
    insert_preview(
        &pool,
        &conversation,
        &message,
        change("/access_notes"),
        "higher",
        false,
    )
    .await
    .unwrap();
    insert_preview(
        &pool,
        &conversation,
        &message,
        change("/bio"),
        "normal",
        false,
    )
    .await
    .unwrap();
    insert_preview(
        &pool,
        &conversation,
        &message,
        change("/floor_minor"),
        "higher",
        true,
    )
    .await
    .unwrap();

    // The changes list keeps the contract's shape.
    for (label, changes) in [
        ("not an array", serde_json::json!({ "path": "/bio" })),
        ("empty", serde_json::json!([])),
        (
            "no after",
            serde_json::json!([{ "path": "/bio", "before": 1 }]),
        ),
        (
            "relative path",
            serde_json::json!([{ "path": "bio", "before": 1, "after": 2 }]),
        ),
    ] {
        assert_eq!(
            refusal(insert_preview(&pool, &conversation, &message, changes, "normal", false).await),
            "action_preview_changes_shape",
            "{label}"
        );
    }

    // At most one run, and only a confirmed preview names one.
    let preview: String = sqlx::query_scalar(
        "SELECT id FROM p_assistant.action_preview
          WHERE conversation_id = $1 AND risk_class = 'normal' LIMIT 1",
    )
    .bind(&conversation)
    .fetch_one(&pool)
    .await
    .unwrap();
    let update = |set: &'static str| {
        let pool = pool.clone();
        let preview = preview.clone();
        async move {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "UPDATE p_assistant.action_preview SET {set} WHERE id = $1"
            )))
            .bind(&preview)
            .execute(&pool)
            .await
        }
    };

    // The contract's item bounds, each beside the value that just fits.
    for (label, set, constraint) in [
        (
            "a repeated capability",
            "required_capabilities = ARRAY['listing.edit', 'listing.edit']",
            "action_preview_capabilities_shape",
        ),
        (
            "a capability outside the pattern",
            "required_capabilities = ARRAY['Listing Edit']",
            "action_preview_capabilities_shape",
        ),
        (
            "a 257-character path",
            "changes = jsonb_build_array(jsonb_build_object('path', '/' || repeat('a', 256), 'before', 1, 'after', 2))",
            "action_preview_changes_shape",
        ),
        (
            "an empty impact",
            "impacts = '[\"\"]'::jsonb",
            "action_preview_impacts_shape",
        ),
        (
            "a 301-character impact",
            "impacts = jsonb_build_array(repeat('x', 301))",
            "action_preview_impacts_shape",
        ),
    ] {
        assert_eq!(refusal(update(set).await), constraint, "{label}");
    }
    update("required_capabilities = ARRAY['listing.edit', 'profile:write']")
        .await
        .unwrap();
    update(
        "changes = jsonb_build_array(jsonb_build_object('path', '/' || repeat('a', 255), 'before', 1, 'after', 2))",
    )
    .await
    .unwrap();
    update("impacts = jsonb_build_array(repeat('x', 300))")
        .await
        .unwrap();

    assert_eq!(
        refusal(update("status = 'confirmed'").await),
        "action_preview_confirmed_names_run"
    );
    assert_eq!(
        refusal(update("confirmed_action_run_id = '01K4D3H2F9Q7A6M5N4P3R2S1TV'").await),
        "action_preview_confirmed_names_run"
    );
    assert_eq!(
        refusal(
            update("status = 'confirmed', confirmed_action_run_id = '01K4D3H2F9Q7A6M5N4P3R2S1TV'")
                .await
        ),
        "action_preview_confirmed_was_consumed"
    );
    update(
        "status = 'confirmed', consumed_at = now(), confirmed_action_run_id = '01K4D3H2F9Q7A6M5N4P3R2S1TV'",
    )
    .await
    .unwrap();
}
