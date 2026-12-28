// SPDX-License-Identifier: Apache-2.0
//! The Rust checks refuse what the schema refuses, by the same constraint name, for the same row.
//!
//! # Why this matters
//!
//! A row Postgres refuses for a CHECK is written to the server log whole — `DETAIL: Failing row
//! contains (…)`, every column clipped to 64 bytes — and cluster `pg` is shared with Gauzy
//! production. For `message`, `conversation` and `action_preview` that is chat text or an access
//! detail (D107 item 4, D108 binding constraint 6). So a writer checks the row in Rust first, and
//! the database's constraint is a backstop that should never fire. The first test shows that the
//! leak is real, the second holds every constraint on both sides, and the third makes sure no
//! constraint on those tables is left out of the second.
//!
//! # Cohorts
//!
//! Every row carries fresh ULIDs and every conversation belongs to a fresh account, so parallel runs
//! and rows left by earlier runs never meet.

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
use ever_now_plugin_assistant::conversations::{
    ConversationRow, ConversationStatus, MessageRole, MessageRow, MessageVia, RetentionPolicyRef,
    RetentionPolicySource, ScopeKind,
};
use ever_now_plugin_assistant::previews::{
    ActionPreviewRow, BUYER_PAY_PATHS, BuyerPayApplies, BuyerPayQuote, CONFIRMATION_SURFACE,
    HIGHER_RISK_PATHS, PreviewStatus, Reversibility, RiskClass, SIDE_EFFECT_CLASS,
};
use ever_now_plugin_assistant::{MIGRATIONS, SCHEMA};
use sqlx::PgPool;
use sqlx::postgres::{PgDatabaseError, PgQueryResult};
use time::{Duration, OffsetDateTime};
use ulid::Ulid;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the checks that keep \
             chat text out of the database log must not be skipped silently"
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

/// Now, at the microsecond precision Postgres stores, so a value read back compares equal.
fn now() -> OffsetDateTime {
    let now = OffsetDateTime::now_utc();
    now.replace_nanosecond(now.nanosecond() / 1_000 * 1_000)
        .expect("a valid nanosecond")
}

/// The constraint a database refusal names, or `None` for a write it accepted.
fn database_says(result: Result<PgQueryResult, sqlx::Error>) -> Option<String> {
    match result {
        Ok(_) => None,
        Err(sqlx::Error::Database(error)) => Some(error.constraint().map_or_else(
            || format!("(no constraint) {}", error.message()),
            str::to_owned,
        )),
        Err(other) => panic!("refused, but not by the database: {other}"),
    }
}

// ─── the rows, written column for column ────────────────────────────────────────────────────────

fn a_conversation() -> ConversationRow {
    let at = now();
    ConversationRow {
        id: ulid(),
        scope_kind: ScopeKind::Account,
        scope_id: format!("acct-{}", ulid()),
        status: ConversationStatus::Active,
        title: Some("Compare Rust consultants".to_owned()),
        next_sequence: 1,
        history_available: false,
        retention_policy: None,
        created_at: at,
        updated_at: at,
        deleted_at: None,
        deletion_receipt_id: None,
    }
}

async fn insert_conversation(
    pool: &PgPool,
    row: &ConversationRow,
) -> Result<PgQueryResult, sqlx::Error> {
    let policy = row.retention_policy.as_ref();
    sqlx::query(
        "INSERT INTO p_assistant.conversation
             (id, scope_kind, scope_id, status, title, next_sequence, history_available,
              retention_policy_source, retention_policy_version, retention_policy_digest,
              created_at, updated_at, deleted_at, deletion_receipt_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)",
    )
    .bind(&row.id)
    .bind(row.scope_kind.as_str())
    .bind(&row.scope_id)
    .bind(row.status.as_str())
    .bind(&row.title)
    .bind(row.next_sequence)
    .bind(row.history_available)
    .bind(policy.map(|policy| policy.source.as_str()))
    .bind(policy.map(|policy| policy.version.as_str()))
    .bind(policy.map(|policy| policy.digest.as_str()))
    .bind(row.created_at)
    .bind(row.updated_at)
    .bind(row.deleted_at)
    .bind(&row.deletion_receipt_id)
    .execute(pool)
    .await
}

fn a_message(conversation: &str) -> MessageRow {
    MessageRow {
        id: ulid(),
        conversation_id: conversation.to_owned(),
        sequence: 1,
        role: MessageRole::User,
        via: MessageVia::Text,
        content: "hello".to_owned(),
        content_digest: hex('a'),
        client_idempotency_key: None,
        attachment_ids: vec![],
        prompt_policy_version: None,
        retrieval_snapshot_id: None,
        attempt_group_id: None,
        created_at: now(),
    }
}

async fn insert_message(pool: &PgPool, row: &MessageRow) -> Result<PgQueryResult, sqlx::Error> {
    sqlx::query(
        "INSERT INTO p_assistant.message
             (id, conversation_id, sequence, role, via, content, content_digest,
              client_idempotency_key, attachment_ids, prompt_policy_version,
              retrieval_snapshot_id, attempt_group_id, created_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
    )
    .bind(&row.id)
    .bind(&row.conversation_id)
    .bind(row.sequence)
    .bind(row.role.as_str())
    .bind(row.via.as_str())
    .bind(&row.content)
    .bind(&row.content_digest)
    .bind(&row.client_idempotency_key)
    .bind(&row.attachment_ids)
    .bind(&row.prompt_policy_version)
    .bind(&row.retrieval_snapshot_id)
    .bind(&row.attempt_group_id)
    .bind(row.created_at)
    .execute(pool)
    .await
}

fn a_preview(conversation: &str, message: &str) -> ActionPreviewRow {
    let at = now();
    ActionPreviewRow {
        id: ulid(),
        scope_kind: ScopeKind::Account,
        scope_id: "acct".to_owned(),
        conversation_id: conversation.to_owned(),
        message_id: message.to_owned(),
        action_id: "listing.update".to_owned(),
        contract_version: 1,
        manifest_digest: hex('a'),
        input_schema_digest: hex('b'),
        input_fingerprint_sha256: hex('c'),
        target_binding_digest: hex('d'),
        expected_target_generation: None,
        policy_version_id: ulid(),
        required_capabilities: vec!["listing.edit".to_owned()],
        risk_class: RiskClass::Normal,
        reversibility: Reversibility::Reversible,
        buyer_pay_quote: None,
        changes: serde_json::json!([{ "path": "/bio", "before": "a", "after": "b" }]),
        impacts: serde_json::json!(["Buyers see the new bio."]),
        status: PreviewStatus::Prepared,
        expires_at: at + Duration::minutes(15),
        consumed_at: None,
        confirmed_action_run_id: None,
        created_at: at,
    }
}

async fn insert_preview(
    pool: &PgPool,
    row: &ActionPreviewRow,
) -> Result<PgQueryResult, sqlx::Error> {
    let quote = row.buyer_pay_quote.as_ref();
    sqlx::query(
        "INSERT INTO p_assistant.action_preview
             (id, scope_kind, scope_id, conversation_id, message_id, action_id, contract_version,
              manifest_digest, side_effect_class, input_schema_digest, input_fingerprint_sha256,
              target_binding_digest, expected_target_generation, policy_version_id,
              required_capabilities, risk_class, reversibility, buyer_pay_quote_ref,
              buyer_pay_currency, buyer_pay_total_minor, buyer_pay_applies_to, changes, impacts,
              confirmation_surface, status, expires_at, consumed_at, confirmed_action_run_id,
              created_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18,
                 $19, $20, $21, $22, $23, $24, $25, $26, $27, $28, $29)",
    )
    .bind(&row.id)
    .bind(row.scope_kind.as_str())
    .bind(&row.scope_id)
    .bind(&row.conversation_id)
    .bind(&row.message_id)
    .bind(&row.action_id)
    .bind(row.contract_version)
    .bind(&row.manifest_digest)
    .bind(SIDE_EFFECT_CLASS)
    .bind(&row.input_schema_digest)
    .bind(&row.input_fingerprint_sha256)
    .bind(&row.target_binding_digest)
    .bind(row.expected_target_generation)
    .bind(&row.policy_version_id)
    .bind(&row.required_capabilities)
    .bind(row.risk_class.as_str())
    .bind(row.reversibility.as_str())
    .bind(quote.map(|quote| quote.quote_ref.as_str()))
    .bind(quote.map(|quote| quote.currency.as_str()))
    .bind(quote.map(|quote| quote.buyer_total_minor))
    .bind(quote.map(|quote| quote.applies_to.as_str()))
    .bind(&row.changes)
    .bind(&row.impacts)
    .bind(CONFIRMATION_SURFACE)
    .bind(row.status.as_str())
    .bind(row.expires_at)
    .bind(row.consumed_at)
    .bind(&row.confirmed_action_run_id)
    .bind(row.created_at)
    .execute(pool)
    .await
}

async fn a_receipt(pool: &PgPool) -> String {
    let id = ulid();
    sqlx::query(
        "INSERT INTO p_assistant.deletion_receipt (id, scope_kind, scope_id, conversation_id, audit_id)
         VALUES ($1, 'account', 'acct', $2, $3)",
    )
    .bind(&id)
    .bind(ulid())
    .bind(ulid())
    .execute(pool)
    .await
    .expect("a deletion receipt");
    id
}

fn a_quote() -> BuyerPayQuote {
    BuyerPayQuote {
        quote_ref: ulid(),
        currency: "USD".to_owned(),
        buyer_total_minor: 700,
        applies_to: BuyerPayApplies::NextAuction,
    }
}

fn a_policy() -> RetentionPolicyRef {
    RetentionPolicyRef {
        source: RetentionPolicySource::Feature012,
        version: "conversation-retention-v1".to_owned(),
        digest: hex('e'),
    }
}

/// A one-change list, to `path`.
fn change(path: &str) -> serde_json::Value {
    serde_json::json!([{ "path": path, "before": 1, "after": 2 }])
}

/// A JSON list of `count` items.
fn many(count: usize, item: impl Fn(usize) -> serde_json::Value) -> serde_json::Value {
    serde_json::Value::Array((0..count).map(item).collect())
}

/// Confirmed the way a Confirm leaves it: consumed, and naming its run.
fn confirmed(row: &mut ActionPreviewRow) {
    row.status = PreviewStatus::Confirmed;
    row.consumed_at = Some(row.created_at);
    row.confirmed_action_run_id = Some(ulid());
}

/// One row, changed from the valid baseline, and the constraint that must refuse it (`None`: both
/// sides accept it).
type Case<R> = (&'static str, Box<dyn Fn(&mut R)>, Option<&'static str>);

/// Runs every case through BOTH sides and returns the constraints the cases reached.
///
/// Each refused case breaks exactly one constraint, so the name is the same whichever order either
/// side checks in.
async fn hold_both_sides<R, F>(
    cases: Vec<Case<R>>,
    baseline: impl Fn() -> R,
    check: impl Fn(&R) -> Option<&'static str>,
    insert: impl Fn(R) -> F,
) -> BTreeSet<&'static str>
where
    F: Future<Output = Result<PgQueryResult, sqlx::Error>>,
{
    let mut reached = BTreeSet::new();
    for (label, change, refused_by) in cases {
        let mut row = baseline();
        change(&mut row);
        let rust = check(&row);
        let database = database_says(insert(row).await);
        assert_eq!(rust, refused_by, "{label}: the Rust check");
        assert_eq!(
            database.as_deref(),
            refused_by,
            "{label}: the database. If the database refuses a row the Rust check accepts, that \
             row's values reach the database log"
        );
        if let Some(constraint) = refused_by {
            reached.insert(constraint);
        }
    }
    reached
}

/// Every CHECK constraint Postgres holds on `table`, by name.
async fn check_constraints(pool: &PgPool, table: &str) -> BTreeSet<String> {
    sqlx::query_scalar::<_, String>(
        "SELECT c.conname::text
           FROM pg_constraint c
           JOIN pg_class t ON t.oid = c.conrelid
           JOIN pg_namespace n ON n.oid = t.relnamespace
          WHERE n.nspname = 'p_assistant' AND t.relname = $1 AND c.contype = 'c'",
    )
    .bind(table)
    .fetch_all(pool)
    .await
    .expect("constraint names")
    .into_iter()
    .collect()
}

/// The reached constraints plus the ones a Rust type holds, equal to what the schema holds.
fn assert_every_constraint_is_held(
    table: &str,
    schema: &BTreeSet<String>,
    reached: &BTreeSet<&'static str>,
    held_by_types: &[&'static str],
) {
    let covered: BTreeSet<String> = reached
        .iter()
        .chain(held_by_types)
        .map(|name| (*name).to_owned())
        .collect();
    assert_eq!(
        &covered, schema,
        "p_assistant.{table}: every CHECK must be refused by the Rust check with a case here, or be \
         unrepresentable in the row type — a constraint left out is one whose refusal logs the row"
    );
}

// ─── the tests ──────────────────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn a_refused_row_reaches_the_database_whole_unless_the_check_stops_it_first() {
    let Some(pool) = pool().await else { return };
    let conversation = a_conversation();
    insert_conversation(&pool, &conversation).await.unwrap();

    let marker = format!("MARKER-{}", ulid());
    let mut message = a_message(&conversation.id);
    message.content = format!("{marker} what I asked in private {}", "x".repeat(20_000));

    // The check refuses it by name, and nothing it hands back carries what the person wrote.
    let refusal = message.check().expect_err("a message over the bound");
    assert_eq!(refusal.constraint, "message_user_content_bounded");
    assert!(!refusal.to_string().contains(&marker));
    assert!(!format!("{refusal:?}").contains(&marker));

    // The known-dirty control: sent anyway, the database refuses it with the row in DETAIL — the
    // same `Failing row contains (…)` line the server writes to its log.
    let Err(sqlx::Error::Database(error)) = insert_message(&pool, &message).await else {
        panic!("the database accepted a message over the bound");
    };
    assert_eq!(error.constraint(), Some("message_user_content_bounded"));
    let detail = error
        .try_downcast_ref::<PgDatabaseError>()
        .and_then(PgDatabaseError::detail)
        .expect("a DETAIL");
    assert!(
        detail.contains("Failing row contains") && detail.contains(&marker),
        "the refusal's DETAIL carries the person's words: {}",
        detail.len()
    );
    // And why a writer never logs a database error with `{:?}`: its Display is the message alone.
    let error = sqlx::Error::Database(error);
    assert!(!error.to_string().contains(&marker));
    assert!(format!("{error:?}").contains(&marker));
}

#[tokio::test]
async fn a_conversation_is_refused_by_the_same_constraint_on_both_sides() {
    let Some(pool) = pool().await else { return };
    let receipt = a_receipt(&pool).await;
    let r = receipt.clone();
    let deleted = move |row: &mut ConversationRow| {
        row.status = ConversationStatus::Deleted;
        row.deleted_at = Some(row.created_at);
        row.title = None;
        row.deletion_receipt_id = Some(r.clone());
    };
    let with_history = |row: &mut ConversationRow| {
        row.history_available = true;
        row.retention_policy = Some(a_policy());
    };
    let cases: Vec<Case<ConversationRow>> = vec![
        ("the baseline", Box::new(|_| {}), None),
        (
            "an id that is not a ULID",
            Box::new(|row| row.id = "not-an-opaque-id".to_owned()),
            Some("conversation_id_check"),
        ),
        (
            "no account",
            Box::new(|row| row.scope_id.clear()),
            Some("conversation_scope_id_check"),
        ),
        (
            "a 121-character title",
            Box::new(|row| row.title = Some("é".repeat(121))),
            Some("conversation_title_check"),
        ),
        (
            "a 120-character title",
            Box::new(|row| row.title = Some("é".repeat(120))),
            None,
        ),
        (
            "sequence 0",
            Box::new(|row| row.next_sequence = 0),
            Some("conversation_next_sequence_check"),
        ),
        ("history under a policy", Box::new(with_history), None),
        (
            "an empty policy version",
            Box::new(move |row| {
                with_history(row);
                row.retention_policy.as_mut().unwrap().version.clear();
            }),
            Some("conversation_retention_policy_version_check"),
        ),
        (
            "a 129-character policy version",
            Box::new(move |row| {
                with_history(row);
                row.retention_policy.as_mut().unwrap().version = "v".repeat(129);
            }),
            Some("conversation_retention_policy_version_check"),
        ),
        (
            "a policy digest in uppercase",
            Box::new(move |row| {
                with_history(row);
                row.retention_policy.as_mut().unwrap().digest = "E".repeat(64);
            }),
            Some("conversation_retention_policy_digest_check"),
        ),
        (
            "history without a policy",
            Box::new(|row| row.history_available = true),
            Some("conversation_history_needs_policy"),
        ),
        (
            "a policy without history",
            Box::new(|row| row.retention_policy = Some(a_policy())),
            Some("conversation_history_needs_policy"),
        ),
        (
            "deleting, with no time it was asked",
            Box::new(|row| row.status = ConversationStatus::Deleting),
            Some("conversation_deleted_at_matches_status"),
        ),
        (
            "active, with a time it was deleted",
            Box::new(|row| row.deleted_at = Some(row.created_at)),
            Some("conversation_deleted_at_matches_status"),
        ),
        (
            "deleting, with its time",
            Box::new(|row| {
                row.status = ConversationStatus::Deleting;
                row.deleted_at = Some(row.created_at);
            }),
            None,
        ),
        (
            "a receipt on an active conversation",
            Box::new({
                let receipt = receipt.clone();
                move |row| row.deletion_receipt_id = Some(receipt.clone())
            }),
            Some("conversation_receipt_only_once_deleting"),
        ),
        ("deleted, with its receipt", Box::new(deleted.clone()), None),
        (
            "deleted, with no receipt",
            Box::new({
                let deleted = deleted.clone();
                move |row| {
                    deleted(row);
                    row.deletion_receipt_id = None;
                }
            }),
            Some("conversation_deleted_has_receipt"),
        ),
        (
            "deleted, keeping its title",
            Box::new({
                let deleted = deleted.clone();
                move |row| {
                    deleted(row);
                    row.title = Some("Compare Rust consultants".to_owned());
                }
            }),
            Some("conversation_deleted_keeps_no_title"),
        ),
        (
            "updated before it was created",
            Box::new(|row| row.updated_at = row.created_at - Duration::seconds(1)),
            Some("conversation_updated_after_created"),
        ),
    ];
    let reached = hold_both_sides(
        cases,
        a_conversation,
        |row| row.check().err().map(|refusal| refusal.constraint),
        |row| {
            let pool = pool.clone();
            async move { insert_conversation(&pool, &row).await }
        },
    )
    .await;
    assert_every_constraint_is_held(
        "conversation",
        &check_constraints(&pool, "conversation").await,
        &reached,
        &[
            "conversation_scope_kind_check",
            "conversation_status_check",
            "conversation_retention_policy_source_check",
            "conversation_policy_whole",
        ],
    );
}

#[tokio::test]
async fn a_message_is_refused_by_the_same_constraint_on_both_sides() {
    let Some(pool) = pool().await else { return };
    let conversation = a_conversation();
    insert_conversation(&pool, &conversation).await.unwrap();
    // A sequence of its own for every row either side might accept, so an accepted case never
    // collides with another on `(conversation_id, sequence)`.
    let next = std::sync::Arc::new(std::sync::atomic::AtomicI64::new(1));
    let baseline = {
        let (id, next) = (conversation.id.clone(), next.clone());
        move || {
            let mut row = a_message(&id);
            row.sequence = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            row
        }
    };
    let assistant_says = |row: &mut MessageRow| {
        row.role = MessageRole::Assistant;
        row.via = MessageVia::Deterministic;
    };
    let ids = |count: usize| (0..count).map(|_| ulid()).collect::<Vec<_>>();
    let cases: Vec<Case<MessageRow>> = vec![
        ("the baseline", Box::new(|_| {}), None),
        (
            "an id that is not a ULID",
            Box::new(|row| row.id = "not-an-opaque-id".to_owned()),
            Some("message_id_check"),
        ),
        (
            "sequence 0",
            Box::new(|row| row.sequence = 0),
            Some("message_sequence_check"),
        ),
        (
            "no content",
            Box::new(|row| row.content.clear()),
            Some("message_content_check"),
        ),
        (
            "a digest in uppercase",
            Box::new(|row| row.content_digest = "A".repeat(64)),
            Some("message_content_digest_check"),
        ),
        (
            "a 15-character idempotency key",
            Box::new(|row| row.client_idempotency_key = Some("k".repeat(15))),
            Some("message_client_idempotency_key_check"),
        ),
        (
            "a 129-character idempotency key",
            Box::new(|row| row.client_idempotency_key = Some("k".repeat(129))),
            Some("message_client_idempotency_key_check"),
        ),
        (
            "a 16-character idempotency key",
            Box::new(|row| row.client_idempotency_key = Some(ulid()[..16].to_owned())),
            None,
        ),
        (
            "an empty prompt policy version",
            Box::new(|row| row.prompt_policy_version = Some(String::new())),
            Some("message_prompt_policy_version_check"),
        ),
        (
            "a retrieval snapshot that is not a ULID",
            Box::new(|row| row.retrieval_snapshot_id = Some("snapshot-1".to_owned())),
            Some("message_retrieval_snapshot_id_check"),
        ),
        (
            "a 20,001-character message from a person",
            Box::new(|row| row.content = "é".repeat(20_001)),
            Some("message_user_content_bounded"),
        ),
        (
            "a 20,000-character message from a person",
            Box::new(|row| row.content = "é".repeat(20_000)),
            None,
        ),
        (
            "a 20,001-character notice from the product",
            Box::new(|row| {
                row.role = MessageRole::SystemNotice;
                row.content = "x".repeat(20_001);
            }),
            None,
        ),
        (
            "an idempotency key on an answer",
            Box::new(move |row| {
                assistant_says(row);
                row.client_idempotency_key = Some("k".repeat(16));
            }),
            Some("message_idempotency_is_a_user_send"),
        ),
        (
            "five attachments",
            Box::new(move |row| row.attachment_ids = ids(5)),
            Some("message_attachments_bounded"),
        ),
        (
            "four attachments",
            Box::new(move |row| row.attachment_ids = ids(4)),
            None,
        ),
        (
            "the same attachment twice",
            Box::new(|row| {
                let id = ulid();
                row.attachment_ids = vec![id.clone(), id];
            }),
            Some("message_attachments_are_upload_ids"),
        ),
        (
            "an attachment that is a path",
            Box::new(|row| row.attachment_ids = vec!["../../etc/passwd".to_owned()]),
            Some("message_attachments_are_upload_ids"),
        ),
        (
            "an attachment on an answer",
            Box::new(move |row| {
                assistant_says(row);
                row.attachment_ids = ids(1);
            }),
            Some("message_attachments_are_user_only"),
        ),
        (
            "a model answer with no prompt policy",
            Box::new(|row| {
                row.role = MessageRole::Assistant;
                row.via = MessageVia::Text;
            }),
            Some("message_model_output_names_its_prompt"),
        ),
        (
            "a model answer with its prompt policy",
            Box::new(|row| {
                row.role = MessageRole::Assistant;
                row.via = MessageVia::Text;
                row.prompt_policy_version = Some("prompt-v1".to_owned());
            }),
            None,
        ),
        (
            "a deterministic answer with no prompt policy",
            Box::new(assistant_says),
            None,
        ),
    ];
    let reached = hold_both_sides(
        cases,
        baseline,
        |row| row.check().err().map(|refusal| refusal.constraint),
        |row| {
            let pool = pool.clone();
            async move { insert_message(&pool, &row).await }
        },
    )
    .await;
    assert_every_constraint_is_held(
        "message",
        &check_constraints(&pool, "message").await,
        &reached,
        &["message_role_check", "message_via_check"],
    );
}

#[tokio::test]
async fn a_preview_is_refused_by_the_same_constraint_on_both_sides() {
    let Some(pool) = pool().await else { return };
    let conversation = a_conversation();
    insert_conversation(&pool, &conversation).await.unwrap();
    let message = a_message(&conversation.id);
    insert_message(&pool, &message).await.unwrap();

    let mut cases: Vec<Case<ActionPreviewRow>> = vec![
        ("the baseline", Box::new(|_| {}), None),
        (
            "an id that is not a ULID",
            Box::new(|row| row.id = "preview-1".to_owned()),
            Some("action_preview_id_check"),
        ),
        (
            "no account",
            Box::new(|row| row.scope_id.clear()),
            Some("action_preview_scope_id_check"),
        ),
        (
            "an action id with no dot",
            Box::new(|row| row.action_id = "listing".to_owned()),
            Some("action_preview_action_id_check"),
        ),
        (
            "an action id in capitals",
            Box::new(|row| row.action_id = "Listing.update".to_owned()),
            Some("action_preview_action_id_check"),
        ),
        (
            "an action id with an underscore in its first segment",
            Box::new(|row| row.action_id = "my_listing.update".to_owned()),
            Some("action_preview_action_id_check"),
        ),
        (
            "an action id with an empty segment",
            Box::new(|row| row.action_id = "listing..update".to_owned()),
            Some("action_preview_action_id_check"),
        ),
        (
            "a 129-character action id",
            Box::new(|row| row.action_id = format!("a.{}", "b".repeat(127))),
            Some("action_preview_action_id_check"),
        ),
        (
            "a three-segment action id with underscores after the first",
            Box::new(|row| row.action_id = "listing.access_details.update2".to_owned()),
            None,
        ),
        (
            "contract version 0",
            Box::new(|row| row.contract_version = 0),
            Some("action_preview_contract_version_check"),
        ),
        (
            "a manifest digest that is short",
            Box::new(|row| {
                row.manifest_digest.pop();
            }),
            Some("action_preview_manifest_digest_check"),
        ),
        (
            "an input schema digest in uppercase",
            Box::new(|row| row.input_schema_digest = "B".repeat(64)),
            Some("action_preview_input_schema_digest_check"),
        ),
        (
            "an input fingerprint that is not hex",
            Box::new(|row| row.input_fingerprint_sha256 = "z".repeat(64)),
            Some("action_preview_input_fingerprint_sha256_check"),
        ),
        (
            "a target digest that is long",
            Box::new(|row| row.target_binding_digest.push('d')),
            Some("action_preview_target_binding_digest_check"),
        ),
        (
            "target generation 0",
            Box::new(|row| row.expected_target_generation = Some(0)),
            Some("action_preview_expected_target_generation_check"),
        ),
        (
            "target generation 1",
            Box::new(|row| row.expected_target_generation = Some(1)),
            None,
        ),
        (
            "a policy version that is not a ULID",
            Box::new(|row| row.policy_version_id = "policy-v1".to_owned()),
            Some("action_preview_policy_version_id_check"),
        ),
        (
            "no capabilities",
            Box::new(|row| row.required_capabilities.clear()),
            Some("action_preview_required_capabilities_check"),
        ),
        (
            "33 capabilities",
            Box::new(|row| {
                row.required_capabilities = (0..33).map(|n| format!("cap.{n}")).collect();
            }),
            Some("action_preview_required_capabilities_check"),
        ),
        (
            "32 capabilities",
            Box::new(|row| {
                row.required_capabilities = (0..32).map(|n| format!("cap.{n}")).collect();
            }),
            None,
        ),
        (
            "a quote ref that is not a ULID",
            Box::new(|row| {
                let mut quote = a_quote();
                quote.quote_ref = "quote-1".to_owned();
                row.buyer_pay_quote = Some(quote);
            }),
            Some("action_preview_buyer_pay_quote_ref_check"),
        ),
        (
            "a currency in lowercase",
            Box::new(|row| {
                let mut quote = a_quote();
                quote.currency = "usd".to_owned();
                row.buyer_pay_quote = Some(quote);
            }),
            Some("action_preview_buyer_pay_currency_check"),
        ),
        (
            "a negative buyer total",
            Box::new(|row| {
                let mut quote = a_quote();
                quote.buyer_total_minor = -1;
                row.buyer_pay_quote = Some(quote);
            }),
            Some("action_preview_buyer_pay_total_minor_check"),
        ),
        (
            "a confirmed run that is not a ULID",
            Box::new(move |row| {
                confirmed(row);
                row.confirmed_action_run_id = Some("run-1".to_owned());
            }),
            Some("action_preview_confirmed_action_run_id_check"),
        ),
        (
            "changes that are not a list",
            Box::new(|row| row.changes = serde_json::json!({ "path": "/bio" })),
            Some("action_preview_changes_shape"),
        ),
        (
            "no changes",
            Box::new(|row| row.changes = serde_json::json!([])),
            Some("action_preview_changes_shape"),
        ),
        (
            "101 changes",
            Box::new(move |row| {
                row.changes = many(
                    101,
                    |n| serde_json::json!({ "path": format!("/f{n}"), "before": 1, "after": 2 }),
                );
            }),
            Some("action_preview_changes_shape"),
        ),
        (
            "100 changes",
            Box::new(move |row| {
                row.changes = many(
                    100,
                    |n| serde_json::json!({ "path": format!("/f{n}"), "before": 1, "after": 2 }),
                );
            }),
            None,
        ),
        (
            "a change with no after",
            Box::new(|row| row.changes = serde_json::json!([{ "path": "/bio", "before": 1 }])),
            Some("action_preview_changes_shape"),
        ),
        (
            "a change that is a sentence",
            Box::new(|row| row.changes = serde_json::json!(["set my bio"])),
            Some("action_preview_changes_shape"),
        ),
        (
            "a change to a relative path",
            Box::new(|row| row.changes = change("bio")),
            Some("action_preview_changes_shape"),
        ),
        (
            "a change to a 257-character path",
            Box::new(move |row| row.changes = change(&format!("/{}", "é".repeat(256)))),
            Some("action_preview_changes_shape"),
        ),
        (
            "a change to a 256-character path",
            Box::new(move |row| row.changes = change(&format!("/{}", "é".repeat(255)))),
            None,
        ),
        (
            "a change whose path is a number",
            Box::new(|row| {
                row.changes = serde_json::json!([{ "path": 7, "before": 1, "after": 2 }]);
            }),
            Some("action_preview_changes_shape"),
        ),
        (
            "a change whose before is null",
            Box::new(|row| {
                row.changes = serde_json::json!([{ "path": "/bio", "before": null, "after": "b" }]);
            }),
            None,
        ),
        (
            "impacts that are not a list",
            Box::new(|row| row.impacts = serde_json::json!("Buyers see the new bio.")),
            Some("action_preview_impacts_shape"),
        ),
        (
            "no impacts",
            Box::new(|row| row.impacts = serde_json::json!([])),
            Some("action_preview_impacts_shape"),
        ),
        (
            "21 impacts",
            Box::new(move |row| row.impacts = many(21, |n| serde_json::json!(format!("i{n}")))),
            Some("action_preview_impacts_shape"),
        ),
        (
            "20 impacts",
            Box::new(move |row| row.impacts = many(20, |n| serde_json::json!(format!("i{n}")))),
            None,
        ),
        (
            "an empty impact",
            Box::new(|row| row.impacts = serde_json::json!([""])),
            Some("action_preview_impacts_shape"),
        ),
        (
            "a 301-character impact",
            Box::new(|row| row.impacts = serde_json::json!(["é".repeat(301)])),
            Some("action_preview_impacts_shape"),
        ),
        (
            "a 300-character impact over two lines",
            Box::new(|row| {
                row.impacts =
                    serde_json::json!([format!("{}\n{}", "é".repeat(150), "é".repeat(149))]);
            }),
            None,
        ),
        (
            "an impact that is a number",
            Box::new(|row| row.impacts = serde_json::json!([7])),
            Some("action_preview_impacts_shape"),
        ),
        (
            "the same capability twice",
            Box::new(|row| {
                row.required_capabilities =
                    vec!["listing.edit".to_owned(), "listing.edit".to_owned()];
            }),
            Some("action_preview_capabilities_shape"),
        ),
        (
            "a capability in capitals with a space",
            Box::new(|row| row.required_capabilities = vec!["Listing Edit".to_owned()]),
            Some("action_preview_capabilities_shape"),
        ),
        (
            "a one-character capability",
            Box::new(|row| row.required_capabilities = vec!["l".to_owned()]),
            Some("action_preview_capabilities_shape"),
        ),
        (
            "capabilities with every allowed punctuation",
            Box::new(|row| {
                row.required_capabilities =
                    vec!["listing.edit".to_owned(), "profile:write-own_2".to_owned()];
            }),
            None,
        ),
        (
            "access details changed at higher risk, with no quote",
            Box::new(move |row| {
                row.changes = change("/access_notes");
                row.risk_class = RiskClass::Higher;
            }),
            None,
        ),
        (
            "a confirmed preview that was consumed and names its run",
            Box::new(confirmed),
            None,
        ),
        (
            "confirmed, naming no run",
            Box::new(move |row| {
                confirmed(row);
                row.confirmed_action_run_id = None;
            }),
            Some("action_preview_confirmed_names_run"),
        ),
        (
            "a run on a preview that is only prepared",
            Box::new(|row| row.confirmed_action_run_id = Some(ulid())),
            Some("action_preview_confirmed_names_run"),
        ),
        (
            "confirmed, never consumed",
            Box::new(move |row| {
                confirmed(row);
                row.consumed_at = None;
            }),
            Some("action_preview_confirmed_was_consumed"),
        ),
        (
            "expiring as it is created",
            Box::new(|row| row.expires_at = row.created_at),
            Some("action_preview_expires_after_creation"),
        ),
    ];
    // D108 items 3 and 4: each of these fields, at normal risk, is refused — with a quote, so the
    // refusal is the risk class and not the missing quote.
    for path in HIGHER_RISK_PATHS {
        cases.push((
            "a higher-risk field at normal risk",
            Box::new(move |row| {
                row.changes = change(path);
                row.buyer_pay_quote = Some(a_quote());
            }),
            Some("action_preview_higher_risk_fields"),
        ));
    }
    // D108 item 3: a floor or paid-after-work change shows what buyers will pay.
    for path in BUYER_PAY_PATHS {
        cases.push((
            "a buyer-pay field at higher risk with no quote",
            Box::new(move |row| {
                row.changes = change(path);
                row.risk_class = RiskClass::Higher;
            }),
            Some("action_preview_floor_carries_quote"),
        ));
        cases.push((
            "a buyer-pay field at higher risk with its quote",
            Box::new(move |row| {
                row.changes = change(path);
                row.risk_class = RiskClass::Higher;
                row.buyer_pay_quote = Some(a_quote());
            }),
            None,
        ));
    }
    let (conversation_id, message_id) = (conversation.id.clone(), message.id.clone());
    let reached = hold_both_sides(
        cases,
        move || a_preview(&conversation_id, &message_id),
        |row| row.check().err().map(|refusal| refusal.constraint),
        |row| {
            let pool = pool.clone();
            async move { insert_preview(&pool, &row).await }
        },
    )
    .await;
    assert_every_constraint_is_held(
        "action_preview",
        &check_constraints(&pool, "action_preview").await,
        &reached,
        &[
            "action_preview_scope_kind_check",
            "action_preview_side_effect_class_check",
            "action_preview_risk_class_check",
            "action_preview_reversibility_check",
            "action_preview_buyer_pay_applies_to_check",
            "action_preview_confirmation_surface_check",
            "action_preview_status_check",
            "action_preview_quote_whole",
        ],
    );
}
