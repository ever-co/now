// SPDX-License-Identifier: Apache-2.0
//! The drain: `mail_outbox` rows → the provider, one row per transaction.
//!
//! # One transaction per row, not per batch
//!
//! A pass claims one unsent row with `FOR UPDATE SKIP LOCKED`, sends it, records the outcome,
//! and commits — then does it again, up to the batch size. The lock is held across the network
//! call on purpose: it is what makes "the outcome and `sent_at` commit together" true, and
//! `SKIP LOCKED` is what lets a second worker take the next row instead of waiting.
//!
//! Claiming a batch and committing once at the end was the obvious alternative and is worse. A
//! database error after forty successful sends rolls back all forty outcomes, and every one of
//! them is re-sent on the next pass — harmless only because of the idempotency key, and forty
//! calls that did not need to happen. One row per transaction bounds the blast radius of any
//! failure to the row it happened on.
//!
//! # The clock
//!
//! Every stamp this module writes — `sent_at`, `next_attempt_at`, `given_up_at` — is
//! `clock_timestamp()`, never `now()`. Postgres's `now()` is the transaction's **start**, and the
//! transaction here starts before the network call and ends after it. A send that ran to its
//! fifteen-second timeout, stamped with `now()` plus the ladder's fifteen-second first rung,
//! would be due again the instant it committed — and re-asked in the same pass, while the
//! provider might still be processing the original. The backoff must be measured from when the
//! answer arrived.
//!
//! # What "given up" means
//!
//! A row the provider refused permanently, that failed the attempt budget, or that was older
//! than [`MAX_AGE`] when the drain first reached it, is marked `given_up_at` and left — unsent,
//! visible, with its reason beside it. It is not deleted and it is not retried; a warning is
//! logged at the moment it stops, and the worker keeps re-emitting the count of such rows,
//! because a mail queue that quietly stops delivering is the failure mode every dashboard
//! misses. The migration file carries the one-line re-arm statement.
//!
//! # What "halted" means
//!
//! A provider that refuses the **caller** — a revoked or under-privileged key, a suspended
//! account, a spent quota — has said nothing about the row it was asked about. The row is
//! therefore charged no attempt (it would otherwise burn its whole budget against an answer that
//! cannot change), it is held for [`PROVIDER_HOLD`], the pass stops claiming, and the worker
//! waits the same hold before the next pass. Filing that as a permanent refusal is how a key
//! rotation once gave up every queued login link in a single pass.

use std::time::Duration;

use ever_now_core::{EverNowError, Result};
use ever_now_db::{backoff_seconds, mark_mail_sent};
use ever_now_notifier_api::{DeliveryError, DeliveryReceipt, MailDelivery, OutboundMail};
use sqlx::{Acquire, PgConnection, Row};
use tracing::{info, warn};

/// How many rows one pass sends at most. The worker loops, so this bounds how long one pass can
/// hold its task — not how much gets sent.
pub const DRAIN_BATCH: usize = 50;

/// How many times a row is attempted before the drain gives up on it.
///
/// On the shared ladder (`15s, 30s, 60s … 10min`) ten attempts span about 45 minutes: three
/// times a magic link's lifetime, so a link that could not be delivered in that window is dead
/// anyway, and long enough that an event mail rides out any outage worth calling one.
pub const MAX_ATTEMPTS: i32 = 10;

/// How long the queue is held after the provider refused the caller ([`DeliveryError::Halt`]).
///
/// One request per hold per worker is what the provider sees while the cause stands: enough to
/// notice the key was fixed within a minute, not enough to be rate-limited for asking.
pub const PROVIDER_HOLD: Duration = Duration::from_secs(60);

/// A row older than this when the drain first reaches it is given up without a send.
///
/// Rows queue while `EVER_NOW_MAIL_PROVIDER=none` — every local stack, and any deployment before
/// the provider was switched on. The day it is, the drain would otherwise mail all of it: magic
/// links whose fifteen-minute tokens died long ago, "you were outbid" for auctions that closed.
/// A day is the bound: a day-old link is harmlessly expired, a day-old event mail is still news;
/// older than that, silence is the correct delivery. The install migration applies the same
/// cutoff once, in bulk.
pub const MAX_AGE: Duration = Duration::from_hours(24);

/// `last_error` is for an operator reading one row, not for archiving a proxy's error page.
const LAST_ERROR_LIMIT: usize = 1000;

/// What one pass did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DrainReport {
    /// Rows this pass claimed and settled.
    pub claimed: usize,
    /// Rows the provider accepted; `sent_at` is set on each.
    pub sent: usize,
    /// Rows that failed retryably and were scheduled again on the backoff ladder.
    pub retried: usize,
    /// Rows the drain stopped trying: a permanent refusal, the attempt budget spent, or a row
    /// past [`MAX_AGE`].
    pub gave_up: usize,
    /// The pass stopped early because the provider refused the **caller**, not a mail. The row
    /// it happened on was charged nothing and is held for [`PROVIDER_HOLD`]; the caller should
    /// wait the same hold before draining again.
    pub halted: bool,
}

impl DrainReport {
    /// Whether the pass found nothing to do.
    #[must_use]
    pub const fn is_idle(&self) -> bool {
        self.claimed == 0
    }
}

fn upstream(error: impl core::fmt::Display) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

/// One drain pass: claim, send and settle up to `batch` rows.
///
/// # Errors
/// [`EverNowError::Upstream`] on a storage failure. The row being worked on is rolled back to
/// exactly what it was; rows already settled by this pass stay settled.
pub async fn drain_pass(
    conn: &mut PgConnection,
    delivery: &dyn MailDelivery,
    batch: usize,
) -> Result<DrainReport> {
    let mut report = DrainReport::default();
    let pacing = delivery.min_interval();
    let mut asked_last = false;
    for _ in 0..batch {
        // Paced BETWEEN transactions, so a provider's rate limit is respected without a row lock
        // being held for the wait — and only after a row that actually reached the provider.
        if asked_last && !pacing.is_zero() {
            tokio::time::sleep(pacing).await;
        }
        let mut tx = conn.begin().await.map_err(upstream)?;
        let Some(claim) = claim_one(&mut tx).await? else {
            tx.rollback().await.map_err(upstream)?;
            break;
        };
        report.claimed += 1;
        if claim.stale {
            asked_last = false;
            expire(&mut tx, &claim.mail, delivery.provider(), &mut report).await?;
        } else {
            asked_last = true;
            let outcome = delivery.send(&claim.mail).await;
            settle(
                &mut tx,
                &claim.mail,
                claim.attempts + 1,
                delivery.provider(),
                outcome,
                &mut report,
            )
            .await?;
        }
        tx.commit().await.map_err(upstream)?;
        if report.halted {
            break;
        }
    }
    if report.claimed > 0 {
        info!(
            claimed = report.claimed,
            sent = report.sent,
            retried = report.retried,
            gave_up = report.gave_up,
            halted = report.halted,
            "mail drain pass"
        );
    }
    Ok(report)
}

/// How many rows the drain has given up on that are still unsent — the number an operator is
/// looking at. The moment a row is given up is logged once; this is what lets the worker keep
/// saying it.
///
/// # Errors
/// [`EverNowError::Upstream`] on a storage failure.
pub async fn given_up_count(conn: &mut PgConnection) -> Result<i64> {
    sqlx::query_scalar(
        "SELECT count(*)::bigint
           FROM p_mail_resend.delivery d
           JOIN mail_outbox m ON m.id = d.outbox_id
          WHERE d.given_up_at IS NOT NULL AND m.sent_at IS NULL",
    )
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)
}

/// One claimed row: the mail, how often it has been attempted, and whether it is past
/// [`MAX_AGE`].
struct Claim {
    mail: OutboundMail,
    attempts: i32,
    stale: bool,
}

/// Claims the oldest row that is unsent, not given up, and due — locking it for this transaction
/// and skipping anything another pass holds.
async fn claim_one(tx: &mut PgConnection) -> Result<Option<Claim>> {
    let row = sqlx::query(
        "SELECT m.id, m.to_email, m.subject, m.body, COALESCE(d.attempts, 0) AS attempts,
                m.created_at < clock_timestamp() - make_interval(secs => $1::float8) AS stale
           FROM mail_outbox m
           LEFT JOIN p_mail_resend.delivery d ON d.outbox_id = m.id
          WHERE m.sent_at IS NULL
            AND (d.outbox_id IS NULL
                 OR (d.given_up_at IS NULL AND d.next_attempt_at <= clock_timestamp()))
          ORDER BY m.id
          LIMIT 1
            FOR UPDATE OF m SKIP LOCKED",
    )
    .bind(MAX_AGE.as_secs_f64())
    .fetch_optional(&mut *tx)
    .await
    .map_err(upstream)?;
    let Some(row) = row else {
        return Ok(None);
    };
    let mail = OutboundMail {
        id: row.try_get("id").map_err(upstream)?,
        to: row.try_get("to_email").map_err(upstream)?,
        subject: row.try_get("subject").map_err(upstream)?,
        text: row.try_get("body").map_err(upstream)?,
    };
    let attempts: i32 = row.try_get("attempts").map_err(upstream)?;
    let stale: bool = row.try_get("stale").map_err(upstream)?;
    Ok(Some(Claim {
        mail,
        attempts,
        stale,
    }))
}

/// Gives up a row that was already past [`MAX_AGE`] when the drain first reached it — without
/// asking the provider, and without charging an attempt: it was never tried.
async fn expire(
    tx: &mut PgConnection,
    mail: &OutboundMail,
    provider: &str,
    report: &mut DrainReport,
) -> Result<()> {
    let reason = format!(
        "queued more than {}h before the drain reached it; not sent by design",
        MAX_AGE.as_secs() / 3600
    );
    warn!(
        mail = mail.id,
        provider,
        reason,
        "mail GIVEN UP unsent — older than MAX_AGE when the drain first reached it"
    );
    record(tx, mail.id, false, 0, Some(&reason), None, true).await?;
    report.gave_up += 1;
    Ok(())
}

/// Records one attempt's outcome on the delivery row — and, on acceptance, stamps `sent_at` on
/// the outbox row in the same transaction.
async fn settle(
    tx: &mut PgConnection,
    mail: &OutboundMail,
    attempt: i32,
    provider: &str,
    outcome: core::result::Result<DeliveryReceipt, DeliveryError>,
    report: &mut DrainReport,
) -> Result<()> {
    match outcome {
        Ok(receipt) => {
            mark_mail_sent(&mut *tx, mail.id).await.map_err(upstream)?;
            record(
                tx,
                mail.id,
                true,
                0,
                None,
                receipt.provider_id.as_deref(),
                false,
            )
            .await?;
            report.sent += 1;
        }
        Err(DeliveryError::Retry(reason)) if attempt < MAX_ATTEMPTS => {
            let delay = backoff_seconds(attempt);
            warn!(
                mail = mail.id,
                attempt,
                retry_in_seconds = delay,
                provider,
                reason,
                "mail send failed; retrying"
            );
            record(tx, mail.id, true, delay, Some(&reason), None, false).await?;
            report.retried += 1;
        }
        Err(DeliveryError::Halt(reason)) => {
            // The caller was refused, not the mail: the row keeps its budget, is held so that
            // no worker hammers the provider with the same bad key, and the pass stops here.
            let hold = i32::try_from(PROVIDER_HOLD.as_secs()).unwrap_or(i32::MAX);
            warn!(
                mail = mail.id,
                provider,
                reason,
                hold_seconds = hold,
                "mail provider refused THIS WORKER, not the mail — check its API key and account; \
                 the queue is held and no row is charged an attempt"
            );
            record(tx, mail.id, false, hold, Some(&reason), None, false).await?;
            report.halted = true;
        }
        Err(error) => {
            let reason = error.message();
            // Loud on purpose: this is the one state nobody discovers by watching throughput.
            // The queue drains, the pass reports idle, and the login link is simply never sent.
            warn!(
                mail = mail.id,
                attempt,
                provider,
                reason,
                "mail GIVEN UP — it will not be retried until an operator re-arms it"
            );
            record(tx, mail.id, true, 0, Some(reason), None, true).await?;
            report.gave_up += 1;
        }
    }
    Ok(())
}

/// Upserts the delivery row. `charge` adds one to the row's own `attempts` — its own, not the
/// value the claim read: the delivery side of the claim's join is not under the row lock, so a
/// pass whose snapshot predates another pass's commit would otherwise overwrite the counter
/// with a stale one and under-count the budget.
async fn record(
    tx: &mut PgConnection,
    outbox_id: i64,
    charge: bool,
    delay_seconds: i32,
    last_error: Option<&str>,
    provider_id: Option<&str>,
    given_up: bool,
) -> Result<()> {
    let last_error = last_error.map(|text| text.chars().take(LAST_ERROR_LIMIT).collect::<String>());
    sqlx::query(
        "INSERT INTO p_mail_resend.delivery
             (outbox_id, attempts, next_attempt_at, last_error, provider_id, given_up_at,
              updated_at)
         VALUES ($1, CASE WHEN $2::bool THEN 1 ELSE 0 END,
                 clock_timestamp() + make_interval(secs => $3::int), $4, $5,
                 CASE WHEN $6::bool THEN clock_timestamp() END, clock_timestamp())
         ON CONFLICT (outbox_id) DO UPDATE
            SET attempts        = p_mail_resend.delivery.attempts
                                  + CASE WHEN $2::bool THEN 1 ELSE 0 END,
                next_attempt_at = EXCLUDED.next_attempt_at,
                last_error      = EXCLUDED.last_error,
                provider_id     = EXCLUDED.provider_id,
                given_up_at     = EXCLUDED.given_up_at,
                updated_at      = EXCLUDED.updated_at",
    )
    .bind(outbox_id)
    .bind(charge)
    .bind(delay_seconds)
    .bind(last_error)
    .bind(provider_id)
    .bind(given_up)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    Ok(())
}
