// SPDX-License-Identifier: Apache-2.0
//! The transactional outbox.
//!
//! The one rule: **events are written in the same transaction as the change that caused them.**
//! Everything the real-time layer promises rests on it. A publisher that wrote to a channel
//! directly could announce a bid that then rolled back, and no amount of downstream care would
//! fix that — the lie would already be on the wire.
//!
//! So [`OutboxWriter`] takes a transaction, not a pool. There is deliberately no way to publish
//! outside one.

use ever_now_core::ports::PendingEvent;
use sqlx::{PgConnection, Row};
use time::OffsetDateTime;
use ulid::Ulid;

use crate::error::{DbError, DbResult};

/// The migration set this crate owns.
pub const CORE_MIGRATIONS: &[ever_now_plugin_api::Migration] = &[
    ever_now_plugin_api::Migration {
        version: 20_260_829_120_000,
        name: "core_outbox",
        sql: include_str!("../migrations/20260829120000_core_outbox.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_260_829_140_000,
        name: "seed_corpus",
        sql: include_str!("../migrations/20260829140000_seed_corpus.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_260_829_160_000,
        name: "core_ledger",
        sql: include_str!("../migrations/20260829160000_core_ledger.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_260_829_180_000,
        name: "core_jobs",
        sql: include_str!("../migrations/20260829180000_core_jobs.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_260_829_200_000,
        name: "seed_slot_preset",
        sql: include_str!("../migrations/20260829200000_seed_slot_preset.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_260_829_210_000,
        name: "seed_board_signals",
        sql: include_str!("../migrations/20260829210000_seed_board_signals.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_260_829_220_000,
        name: "seed_concurrency",
        sql: include_str!("../migrations/20260829220000_seed_concurrency.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_260_830_120_000,
        name: "ledger_idempotency",
        sql: include_str!("../migrations/20260830120000_ledger_idempotency.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_260_830_150_000,
        name: "ledger_entry_dimensions",
        sql: include_str!("../migrations/20260830150000_ledger_entry_dimensions.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_260_830_220_000,
        name: "ledger_read_paths",
        sql: include_str!("../migrations/20260830220000_ledger_read_paths.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_260_830_230_000,
        name: "core_identity",
        sql: include_str!("../migrations/20260830230000_core_identity.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_260_901_120_000,
        name: "rail_dispatch",
        sql: include_str!("../migrations/20260901120000_rail_dispatch.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_260_901_130_000,
        name: "rail_resolution_winner",
        sql: include_str!("../migrations/20260901130000_rail_resolution_winner.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_260_902_120_000,
        name: "checkout_intent",
        sql: include_str!("../migrations/20260902120000_checkout_intent.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_260_902_120_100,
        name: "account_activation",
        sql: include_str!("../migrations/20260902120100_account_activation.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_260_902_120_200,
        name: "rail_event_inbox",
        sql: include_str!("../migrations/20260902120200_rail_event_inbox.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_260_903_100_000,
        name: "staff_scopes_and_2fa",
        sql: include_str!("../migrations/20260903100000_staff_scopes_and_2fa.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_260_903_120_000,
        name: "checkout_hardening",
        sql: include_str!("../migrations/20260903120000_checkout_hardening.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_260_904_120_000,
        name: "handle_hold",
        sql: include_str!("../migrations/20260904120000_handle_hold.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_260_905_140_000,
        name: "ledger_attestation_ref",
        sql: include_str!("../migrations/20260905140000_ledger_attestation_ref.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_260_905_180_000,
        name: "operator_api_keys",
        sql: include_str!("../migrations/20260905180000_operator_api_keys.sql"),
    },
    // Numbered after `operator_api_keys`, never beside it. Two migrations with one version is not
    // a conflict git can see — both files exist, both are registered, and the applier orders them
    // by a number they share.
    ever_now_plugin_api::Migration {
        version: 20_260_905_190_000,
        name: "scope_seller_kind",
        sql: include_str!("../migrations/20260905190000_scope_seller_kind.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_260_913_120_000,
        name: "handle_retirement",
        sql: include_str!("../migrations/20260913120000_handle_retirement.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_261_021_130_000,
        name: "fee_schedule",
        sql: include_str!("../migrations/20261021130000_fee_schedule.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_261_025_120_000,
        name: "seller_workspace",
        sql: include_str!("../migrations/20261025120000_seller_workspace.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_261_029_120_000,
        name: "scope_payee_register",
        sql: include_str!("../migrations/20261029120000_scope_payee_register.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_261_029_120_100,
        name: "rail_call_payee_position",
        sql: include_str!("../migrations/20261029120100_rail_call_payee_position.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_261_031_120_000,
        name: "workspace_events_read_scope",
        sql: include_str!("../migrations/20261031120000_workspace_events_read_scope.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_261_031_130_000,
        name: "job_block_capture_index",
        sql: include_str!("../migrations/20261031130000_job_block_capture_index.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_261_031_160_000,
        name: "checkout_intent_engagement_ref",
        sql: include_str!("../migrations/20261031160000_checkout_intent_engagement_ref.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_261_031_180_000,
        name: "checkout_intent_engagement_ref_comment",
        sql: include_str!(
            "../migrations/20261031180000_checkout_intent_engagement_ref_comment.sql"
        ),
    },
    // The checkout's `purchase` kind and its frozen quote (spec 037 FR-011).
    ever_now_plugin_api::Migration {
        version: 20_261_101_090_000,
        name: "checkout_purchase",
        sql: include_str!("../migrations/20261101090000_checkout_purchase.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_261_106_150_000,
        name: "rail_resolution_capture_failed",
        sql: include_str!("../migrations/20261106150000_rail_resolution_capture_failed.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_261_206_180_000,
        name: "oidc_sign_in",
        sql: include_str!("../migrations/20261206180000_oidc_sign_in.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_261_208_120_000,
        name: "workspace_staff_provisioned",
        sql: include_str!("../migrations/20261208120000_workspace_staff_provisioned.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_261_208_140_000,
        name: "workspace_page",
        sql: include_str!("../migrations/20261208140000_workspace_page.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_261_208_160_000,
        name: "checkout_intent_return_to",
        sql: include_str!("../migrations/20261208160000_checkout_intent_return_to.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_261_209_100_000,
        name: "outbox_written_by",
        sql: include_str!("../migrations/20261209100000_outbox_written_by.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_261_209_110_000,
        name: "totp_replacement",
        sql: include_str!("../migrations/20261209110000_totp_replacement.sql"),
    },
    ever_now_plugin_api::Migration {
        version: 20_261_211_110_000,
        name: "checkout_trial",
        sql: include_str!("../migrations/20261211110000_checkout_trial.sql"),
    },
];

// A migration file that is not listed above does not exist as far as the database is concerned.
// `include_str!` fails the build on a missing FILE, but nothing fails when a file is present and
// simply never registered — which is silent, and was: the ledger idempotency index sat on disk
// unapplied while the code above it assumed a database backstop that was not there.
//
// The test below is the cheapest guard against a repeat: it reads the directory and requires every
// `.sql` in it to appear in the set.

/// The core's migration set.
#[must_use]
pub const fn core_migration_set() -> ever_now_plugin_api::MigrationSet {
    ever_now_plugin_api::MigrationSet {
        schema: "core",
        migrations: CORE_MIGRATIONS,
    }
}

/// A row as the dispatcher reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxRow {
    /// ULID; the consumer's idempotency key.
    pub id: Ulid,
    /// Gapless position within the topic.
    pub seq: i64,
    /// The fan-out key.
    pub topic: String,
    /// What happened.
    pub event_type: String,
    /// The facts.
    pub data: serde_json::Value,
}

/// Writes events into the outbox, inside a caller-owned transaction.
pub struct OutboxWriter;

impl OutboxWriter {
    /// Appends one event, assigning its id and per-topic sequence.
    ///
    /// Takes `&mut PgConnection` so it can only be called with a transaction (or a connection the
    /// caller is already driving) — never with a pool. The sequence is assigned under the topic
    /// counter's row lock, so two concurrent writers to one topic serialise and neither can
    /// produce a duplicate or a gap.
    ///
    /// # Errors
    /// [`DbError::Sql`] if the insert fails.
    pub async fn append(tx: &mut PgConnection, event: &PendingEvent) -> DbResult<OutboxRow> {
        // Upsert-and-lock in one statement: the RETURNING gives us the new value while the row
        // stays locked for the rest of the transaction.
        let seq: i64 = sqlx::query(
            "INSERT INTO ever_now_topic_seq (topic, last_seq) VALUES ($1, 1)
             ON CONFLICT (topic) DO UPDATE SET last_seq = ever_now_topic_seq.last_seq + 1
             RETURNING last_seq",
        )
        .bind(&event.topic)
        .fetch_one(&mut *tx)
        .await
        .map_err(DbError::sql)?
        .try_get("last_seq")
        .map_err(DbError::sql)?;

        let id = Ulid::new();
        sqlx::query(
            "INSERT INTO ever_now_outbox (id, topic, seq, event_type, data)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(id.to_string())
        .bind(&event.topic)
        .bind(seq)
        .bind(&event.event_type)
        .bind(&event.data)
        .execute(&mut *tx)
        .await
        .map_err(DbError::sql)?;

        Ok(OutboxRow {
            id,
            seq,
            topic: event.topic.clone(),
            event_type: event.event_type.clone(),
            data: event.data.clone(),
        })
    }

    /// Reads undelivered rows in commit order, oldest first.
    ///
    /// # Errors
    /// [`DbError::Sql`] if the query fails.
    pub async fn undispatched(conn: &mut PgConnection, limit: i64) -> DbResult<Vec<OutboxRow>> {
        let rows = sqlx::query(
            "SELECT id, seq, topic, event_type, data FROM ever_now_outbox
             WHERE dispatched_at IS NULL ORDER BY id LIMIT $1",
        )
        .bind(limit)
        .fetch_all(&mut *conn)
        .await
        .map_err(DbError::sql)?;

        rows.iter().map(parse_row).collect()
    }

    /// Replays a topic's history after `after_seq`, for a resuming subscriber.
    ///
    /// # Errors
    /// [`DbError::Sql`] if the query fails.
    pub async fn replay(
        conn: &mut PgConnection,
        topic: &str,
        after_seq: i64,
        limit: i64,
    ) -> DbResult<Vec<OutboxRow>> {
        let rows = sqlx::query(
            "SELECT id, seq, topic, event_type, data FROM ever_now_outbox
             WHERE topic = $1 AND seq > $2 ORDER BY seq LIMIT $3",
        )
        .bind(topic)
        .bind(after_seq)
        .bind(limit)
        .fetch_all(&mut *conn)
        .await
        .map_err(DbError::sql)?;

        rows.iter().map(parse_row).collect()
    }

    /// Reads rows back by id, oldest first — what a process fetches when it hears that they were
    /// dispatched. Ids that do not exist are simply absent.
    ///
    /// # Errors
    /// [`DbError::Sql`] if the query fails.
    pub async fn by_ids(conn: &mut PgConnection, ids: &[Ulid]) -> DbResult<Vec<OutboxRow>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let as_text: Vec<String> = ids.iter().map(std::string::ToString::to_string).collect();
        let rows = sqlx::query(
            "SELECT id, seq, topic, event_type, data FROM ever_now_outbox
             WHERE id = ANY($1) ORDER BY id",
        )
        .bind(&as_text)
        .fetch_all(&mut *conn)
        .await
        .map_err(DbError::sql)?;

        rows.iter().map(parse_row).collect()
    }

    /// Marks rows delivered and announces them on [`DISPATCHED_CHANNEL`], in one statement.
    ///
    /// # Every process hears it, and only what this call marked
    ///
    /// Every API process runs a dispatcher and owns a hub, and a row is marked by exactly one of
    /// them. The `NOTIFY` is what carries the row to the others: every process listens, fetches the
    /// ids it hears and publishes them into its own hub ([`crate::PgAnnouncements`]). It names only
    /// the rows this statement changed, so a row is announced once however many dispatchers raced
    /// for it, and it is delivered when — and only if — the marking commits. It runs in the
    /// dispatcher's statement, never in a domain transaction, so a full notification queue can
    /// fail a dispatcher pass (which is retried) but never a bid or a payment.
    ///
    /// Payloads carry ids only (no event data, no person), at most [`ANNOUNCE_CHUNK`] per
    /// notification: 200 ULIDs and their commas are 5,399 bytes, under Postgres' 8,000-byte limit.
    ///
    /// # The rows are locked in id order, then updated
    ///
    /// Two passes often mark overlapping batches. A plain `UPDATE … WHERE id = ANY($1)` locks rows in
    /// the order its plan visits them, which flips between index and heap order with the batch
    /// size, and two passes on opposite plans deadlock. The subquery's `ORDER BY id FOR UPDATE`
    /// takes every lock in one order, so a second pass waits for the first and then finds those rows
    /// already marked.
    ///
    /// # Errors
    /// [`DbError::Sql`] if the update fails.
    pub async fn mark_dispatched(conn: &mut PgConnection, ids: &[Ulid]) -> DbResult<u64> {
        if ids.is_empty() {
            return Ok(0);
        }
        let as_text: Vec<String> = ids.iter().map(std::string::ToString::to_string).collect();
        let row = sqlx::query(
            "WITH marked AS (
                 UPDATE ever_now_outbox SET dispatched_at = now()
                  WHERE id IN (SELECT id FROM ever_now_outbox
                                WHERE id = ANY($1) AND dispatched_at IS NULL
                                ORDER BY id
                                FOR UPDATE)
                 RETURNING id
             ), chunks AS (
                 SELECT min(id) AS first, string_agg(id, ',' ORDER BY id) AS ids
                   FROM (SELECT id, (row_number() OVER (ORDER BY id) - 1) / $3 AS chunk
                           FROM marked) numbered
                  GROUP BY chunk
             )
             SELECT (SELECT count(*) FROM marked) AS marked,
                    (SELECT count(*) FROM (SELECT pg_notify($2, ids) FROM chunks
                                            ORDER BY first) sent) AS announcements",
        )
        .bind(&as_text)
        .bind(DISPATCHED_CHANNEL)
        .bind(ANNOUNCE_CHUNK)
        .fetch_one(&mut *conn)
        .await
        .map_err(DbError::sql)?;
        let marked: i64 = row.try_get("marked").map_err(DbError::sql)?;
        Ok(marked.unsigned_abs())
    }
}

/// The channel [`OutboxWriter::mark_dispatched`] announces marked ids on.
pub const DISPATCHED_CHANNEL: &str = "ever_now_outbox_dispatched";

/// The most ids one announcement carries.
pub const ANNOUNCE_CHUNK: i64 = 200;

fn parse_row(row: &sqlx::postgres::PgRow) -> DbResult<OutboxRow> {
    let id: String = row.try_get("id").map_err(DbError::sql)?;
    Ok(OutboxRow {
        id: Ulid::from_string(&id)
            .map_err(|e| DbError::Sql(format!("outbox row has a malformed ULID `{id}`: {e}")))?,
        seq: row.try_get("seq").map_err(DbError::sql)?,
        topic: row.try_get("topic").map_err(DbError::sql)?,
        event_type: row.try_get("event_type").map_err(DbError::sql)?,
        data: row.try_get("data").map_err(DbError::sql)?,
    })
}

/// Claims one due job for this worker, or returns `None`.
///
/// `FOR UPDATE SKIP LOCKED` is what allows many workers to drain the queue concurrently without
/// coordinating: each claims a row nobody else holds, and a worker that is slow blocks only itself.
/// Without `SKIP LOCKED` the workers queue behind one another and the pool is effectively serial.
///
/// # Errors
/// [`DbError::Sql`] if the query fails.
pub async fn claim_job(
    conn: &mut PgConnection,
) -> DbResult<Option<(i64, String, serde_json::Value)>> {
    let row = sqlx::query(
        "UPDATE ever_now_job SET claimed_at = now(), attempts = attempts + 1
         WHERE id = (
             SELECT id FROM ever_now_job
             -- A claim older than five minutes is a worker that died mid-job: the job's own
             -- transaction rolled back with it, so re-claiming is safe and the alternative is a
             -- job that is never run again while every check stays green.
             WHERE (claimed_at IS NULL OR claimed_at < now() - interval '5 minutes')
               AND completed_at IS NULL
               -- A parked job is one a human must look at: a permanent rail failure, a decline, or
               -- an attempt cap reached. Re-claiming it would either spin against a rail that will
               -- refuse for ever, or — worse — retry a movement whose outcome is already known.
               AND parked_at IS NULL
               AND (run_at IS NULL OR run_at <= now())
             ORDER BY run_at NULLS FIRST, id
             FOR UPDATE SKIP LOCKED
             LIMIT 1
         )
         RETURNING id, kind, payload",
    )
    .fetch_optional(&mut *conn)
    .await
    .map_err(DbError::sql)?;

    row.map(|row| {
        Ok((
            row.try_get("id").map_err(DbError::sql)?,
            row.try_get("kind").map_err(DbError::sql)?,
            row.try_get("payload").map_err(DbError::sql)?,
        ))
    })
    .transpose()
}

/// Claims one **named** job, subject to exactly the same conditions as [`claim_job`].
///
/// Returns `None` when that job does not exist, is completed, is parked, is not yet due, or is
/// already claimed by a live worker — the same answers [`claim_job`] gives, so a caller cannot use
/// this to run something the queue would refuse to hand out.
///
/// # Why this exists beside `claim_job`
///
/// Two callers want it. An operator re-running one movement after fixing what stopped it should go
/// through the queue's own rules rather than around them. And a test that must drive **its own**
/// job — on a database shared with every other test in the run — otherwise has to call
/// `work_once`, which drains the whole queue and would execute other tests' movements against this
/// test's payment rail. That is not a hypothetical: it is what the first run of the rail-dispatch
/// suite did, and every money assertion in it was measuring somebody else's rail.
///
/// # Errors
/// [`DbError::Sql`] if the query fails.
pub async fn claim_job_by_id(
    conn: &mut PgConnection,
    id: i64,
) -> DbResult<Option<(i64, String, serde_json::Value)>> {
    let row = sqlx::query(
        "UPDATE ever_now_job SET claimed_at = now(), attempts = attempts + 1
         WHERE id = (
             SELECT id FROM ever_now_job
             WHERE id = $1
               AND (claimed_at IS NULL OR claimed_at < now() - interval '5 minutes')
               AND completed_at IS NULL
               AND parked_at IS NULL
               AND (run_at IS NULL OR run_at <= now())
             FOR UPDATE SKIP LOCKED
         )
         RETURNING id, kind, payload",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(DbError::sql)?;

    row.map(|row| {
        Ok((
            row.try_get("id").map_err(DbError::sql)?,
            row.try_get("kind").map_err(DbError::sql)?,
            row.try_get("payload").map_err(DbError::sql)?,
        ))
    })
    .transpose()
}

/// Marks a claimed job finished.
///
/// # Errors
/// [`DbError::Sql`] if the update fails.
pub async fn complete_job(conn: &mut PgConnection, id: i64) -> DbResult<()> {
    sqlx::query("UPDATE ever_now_job SET completed_at = now() WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await
        .map_err(DbError::sql)?;
    Ok(())
}

/// Marks a claimed job finished — only while the claim is still `claim`, the stamp the caller read
/// when it began. `false` means it is not: the claim went stale and another worker took the job
/// over (`claim_job` re-hands a claim older than five minutes), and the caller must roll back
/// whatever its transaction did, or a slow run and its takeover both publish the job's effects.
///
/// Inside the caller's transaction: a takeover that has already claimed makes this match nothing;
/// one that tries to claim after this update waits on the row and then finds it completed.
///
/// # Errors
/// [`DbError::Sql`] if the update fails.
pub async fn complete_claimed_job(
    conn: &mut PgConnection,
    id: i64,
    claim: Option<OffsetDateTime>,
) -> DbResult<bool> {
    let done = sqlx::query(
        "UPDATE ever_now_job SET completed_at = now()
          WHERE id = $1 AND claimed_at IS NOT DISTINCT FROM $2 AND completed_at IS NULL",
    )
    .bind(id)
    .bind(claim)
    .execute(&mut *conn)
    .await
    .map_err(DbError::sql)?;
    Ok(done.rows_affected() == 1)
}

/// Enqueues a job inside the caller's transaction.
///
/// # Errors
/// [`DbError::Sql`] if the insert fails.
pub async fn enqueue_job(tx: &mut PgConnection, job: &ever_now_core::JobSpec) -> DbResult<i64> {
    sqlx::query("INSERT INTO ever_now_job (kind, payload, run_at) VALUES ($1, $2, $3) RETURNING id")
        .bind(&job.kind)
        .bind(&job.payload)
        .bind(job.run_at)
        .fetch_one(&mut *tx)
        .await
        .map_err(DbError::sql)?
        .try_get("id")
        .map_err(DbError::sql)
}

/// Enqueues a job **at most once** for `dedupe_key`, inside the caller's transaction.
///
/// Returns the new job's id, or `None` when a job already holds that key — which is a success, not
/// a failure: the work is already queued or already done.
///
/// # Why the database decides and not the caller
///
/// The obvious shape is "select, and insert if absent". Under two concurrent appliers of the same
/// replayed command both selects find nothing and both insert, and the money moves twice. The
/// partial unique index makes the second insert a no-op with no read at all, which is the only
/// version that holds when the two callers are on separate connections.
///
/// [`enqueue_job`] is deliberately left alone rather than grown a parameter: the two callers want
/// different guarantees, and a single function with an `Option` would let a caller that needed the
/// guarantee pass `None` and lose it silently.
///
/// # Errors
/// [`DbError::Sql`] if the insert fails.
pub async fn enqueue_job_once(
    tx: &mut PgConnection,
    job: &ever_now_core::JobSpec,
    dedupe_key: &str,
) -> DbResult<Option<i64>> {
    let row = sqlx::query(
        "INSERT INTO ever_now_job (kind, payload, run_at, dedupe_key) VALUES ($1, $2, $3, $4)
         ON CONFLICT (dedupe_key) WHERE dedupe_key IS NOT NULL DO NOTHING
         RETURNING id",
    )
    .bind(&job.kind)
    .bind(&job.payload)
    .bind(job.run_at)
    .bind(dedupe_key)
    .fetch_optional(&mut *tx)
    .await
    .map_err(DbError::sql)?;

    row.map(|row| row.try_get("id").map_err(DbError::sql))
        .transpose()
}

/// Stops a job permanently and records why.
///
/// **Parked is not completed.** `completed_at` says the work happened; a parked job's work did
/// *not* happen, and the difference is the whole point — a permanently failed refund that is
/// marked complete tells every reader the buyer was repaid. Parking leaves the obligation standing
/// in the ledger, which is the true statement, and takes the job out of the claim path so it stops
/// spinning against a rail that will refuse for ever.
///
/// # Errors
/// [`DbError::Sql`] if the update fails.
pub async fn park_job(conn: &mut PgConnection, id: i64, error: &str) -> DbResult<()> {
    sqlx::query(
        "UPDATE ever_now_job SET parked_at = now(), claimed_at = NULL, last_error = $2 WHERE id = $1",
    )
    .bind(id)
    .bind(error)
    .execute(&mut *conn)
    .await
    .map_err(DbError::sql)?;
    Ok(())
}

/// Counts persistent terminal jobs that still need an operator.
///
/// Parked is deliberately queried independently of throughput: a queue can be idle and green
/// while stopped money work remains. The worker reports this count at boot and whenever it changes,
/// satisfying D95's requirement that PARKED is visible rather than a silent non-success state.
///
/// # Errors
/// [`DbError::Sql`] if the count cannot be read.
pub async fn parked_job_count(conn: &mut PgConnection) -> DbResult<i64> {
    sqlx::query_scalar(
        "SELECT COUNT(*)::bigint
           FROM ever_now_job
          WHERE parked_at IS NOT NULL AND completed_at IS NULL",
    )
    .fetch_one(&mut *conn)
    .await
    .map_err(DbError::sql)
}

/// One parked job, as an operator needs to see it.
#[derive(Debug, Clone)]
pub struct ParkedJob {
    /// The row id — what an operator quotes when they ask about one.
    pub id: i64,
    /// The job kind, e.g. `payout.transfer`. The first thing that says whether money is stopped.
    pub kind: String,
    /// When it stopped. The age is the first thing worth knowing: a job parked minutes ago during a
    /// provider blip is a different object from one parked last month.
    pub parked_at: OffsetDateTime,
    /// How many times it ran before it stopped — the difference between "poisoned on arrival" and
    /// "retried until the backoff gave up".
    pub attempts: i32,
    /// Why, in the words the parking site recorded. `None` only for a row parked before
    /// [`park_job`] began writing one, which no current path does.
    pub last_error: Option<String>,
}

/// The parked jobs themselves — [`parked_job_count`]'s detail.
///
/// # Why this exists
///
/// The worker warns *"persistent PARKED jobs require operator attention"* at boot and whenever the
/// count moves, which is D95 §Q17's requirement that a terminal non-success be **observable**. A
/// count alone gives **no way for an operator to see what they are**: no CLI command, no route, and the
/// API image carries no `psql`. Observability without actionability trains people to read the
/// warning and do nothing, which is the state it was in.
///
/// Read-only by construction, and ordered oldest first, because the oldest parked job is the one
/// whose blast radius has had the longest to grow.
///
/// # Errors
/// [`DbError::Sql`] if the rows cannot be read.
pub async fn parked_jobs(conn: &mut PgConnection, limit: i64) -> DbResult<Vec<ParkedJob>> {
    let rows = sqlx::query(
        "SELECT id, kind, parked_at, attempts, last_error
           FROM ever_now_job
          WHERE parked_at IS NOT NULL AND completed_at IS NULL
          ORDER BY parked_at
          LIMIT $1",
    )
    .bind(limit)
    .fetch_all(&mut *conn)
    .await
    .map_err(DbError::sql)?;
    rows.iter()
        .map(|row| {
            Ok(ParkedJob {
                id: row.try_get("id").map_err(DbError::sql)?,
                kind: row.try_get("kind").map_err(DbError::sql)?,
                parked_at: row.try_get("parked_at").map_err(DbError::sql)?,
                attempts: row.try_get("attempts").map_err(DbError::sql)?,
                last_error: row.try_get("last_error").map_err(DbError::sql)?,
            })
        })
        .collect()
}

/// Releases a claimed job for a later retry, backing off by attempt count, and records why.
///
/// Returns the delay actually applied, so a caller can log the real number rather than the one it
/// hoped for — or `None` when the job is no longer held under `claim`, the stamp the caller read
/// when it began (spec 033): a claim older than five minutes is handed to
/// another worker, and a slow run's retry must not reschedule the job that worker now holds.
///
/// # Why exponential and why capped
///
/// A flat 60-second retry is fine for a job that failed on a bug and
/// hopeless for one failing on a rail outage: it hammers a struggling provider at a constant rate
/// for as long as the outage lasts. Doubling backs away; the cap stops a long outage from pushing
/// the retry beyond the point where anyone is still watching.
///
/// The numbers are provisional — how long a real outage should be absorbed before a human is
/// involved is an operations decision, still to be decided and deliberately not invented here.
///
/// # Errors
/// [`DbError::Sql`] if the update fails.
pub async fn release_job_with_backoff(
    conn: &mut PgConnection,
    id: i64,
    claim: Option<OffsetDateTime>,
    attempts: i32,
    error: &str,
) -> DbResult<Option<i32>> {
    let delay = backoff_seconds(attempts);
    let released = sqlx::query(
        "UPDATE ever_now_job
            SET claimed_at = NULL,
                run_at = now() + make_interval(secs => $2::int),
                last_error = $3
          WHERE id = $1 AND claimed_at IS NOT DISTINCT FROM $4 AND completed_at IS NULL",
    )
    .bind(id)
    .bind(delay)
    .bind(error)
    .bind(claim)
    .execute(&mut *conn)
    .await
    .map_err(DbError::sql)?;
    Ok((released.rows_affected() == 1).then_some(delay))
}

/// The first retry delay, in seconds.
pub const BACKOFF_BASE_SECONDS: i32 = 15;
/// The longest a retry is ever deferred, in seconds (10 minutes).
pub const BACKOFF_CAP_SECONDS: i32 = 600;

/// `15s, 30s, 60s, …` capped at [`BACKOFF_CAP_SECONDS`].
///
/// Saturating rather than shifting: `attempts` comes from a database column, and a wrapped shift on
/// an absurd value would compute a *shorter* delay than the previous attempt — a backoff that
/// speeds up under pressure is worse than none.
#[must_use]
pub const fn backoff_seconds(attempts: i32) -> i32 {
    let steps = if attempts > 0 { attempts - 1 } else { 0 };
    if steps >= 16 {
        return BACKOFF_CAP_SECONDS;
    }
    let scaled = BACKOFF_BASE_SECONDS.saturating_mul(1_i32 << steps);
    if scaled > BACKOFF_CAP_SECONDS {
        BACKOFF_CAP_SECONDS
    } else {
        scaled
    }
}

#[cfg(test)]
mod migration_registry_tests {
    use super::CORE_MIGRATIONS;

    /// **Every migration file on disk must be registered.**
    ///
    /// `CORE_MIGRATIONS` is a hand-written list, not a directory scan, so adding a `.sql` file is
    /// not the same as adding a migration. `include_str!` catches a *missing* file at compile time;
    /// nothing catches an *unregistered* one — the build stays green, the tests stay green, and the
    /// schema quietly lacks whatever the file was for.
    ///
    /// That is not hypothetical. The ledger idempotency index (20260830120000) was written, and the
    /// code that relied on it documented a database backstop, while the file sat unapplied because
    /// this list had not been updated. The index was absent from the live database and only a
    /// direct `\d ledger_entry` revealed it.
    #[test]
    fn every_migration_file_is_registered() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/migrations");
        let mut on_disk: Vec<String> = std::fs::read_dir(dir)
            .expect("migrations directory")
            .filter_map(|entry| {
                let name = entry.ok()?.file_name().to_string_lossy().into_owned();
                std::path::Path::new(&name)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("sql"))
                    .then_some(name)
            })
            .collect();
        on_disk.sort();

        assert!(
            !on_disk.is_empty(),
            "found no .sql files — this test would pass vacuously, which is worse than failing"
        );

        for file in &on_disk {
            // Files are named `<version>_<name>.sql`; the registry holds both halves separately.
            let (version, rest) = file.split_once('_').expect("versioned filename");
            let name = rest.trim_end_matches(".sql");
            let registered = CORE_MIGRATIONS.iter().any(|migration| {
                migration.name == name && migration.version.to_string() == version
            });
            assert!(
                registered,
                "migration file `{file}` is not in CORE_MIGRATIONS, so it will never be applied. \
                 Add it to the list in this file."
            );
        }

        assert_eq!(
            CORE_MIGRATIONS.len(),
            on_disk.len(),
            "the registry and the directory disagree: {} registered, {} on disk",
            CORE_MIGRATIONS.len(),
            on_disk.len()
        );
    }
}
