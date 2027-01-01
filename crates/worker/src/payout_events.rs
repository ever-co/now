// SPDX-License-Identifier: Apache-2.0
//! **`payout.paid`: Ever Now paid the seller of record** (spec 033 FR-016, A6, SC-004).
//!
//! # Not Stripe's `payout.paid`
//!
//! Stripe sends an event of the same name when a connected account's balance leaves for its BANK;
//! this product receives that one (`crates/plugins/payments-stripe/src/webhook.rs`) and books it as
//! `money.paid_out`. This one is outbound and earlier: the moment the rail accepted a TRANSFER from
//! Ever Now to the payee's connected account — the `money.transferred` movement. The name is
//! kept (OP-033-3); the catalogue's summary and `/docs/api` say which it is.
//!
//! # Published in the transaction that records the rail's answer
//!
//! The dispatcher's phase three finishes the transfer's `ever_now_rail_call` row, completes the job
//! and writes this row in ONE transaction (D13): the event cannot exist without the success that
//! justifies it, and a transfer the rail refused publishes nothing. A seeded movement (the demo
//! corpus, which never reaches a rail) publishes nothing either.
//!
//! # The amount is the ledger's, so the lines reconcile by construction
//!
//! `amount_minor` is the `Transfer` command's amount — the very number the applier posted as the
//! `money.transferred` entry that discharged `seller:{handle}` — and `payout_id` is that entry's id,
//! which is also the `id` the workspace read-back (`GET /v1/seller-workspace/payouts`) lists the
//! transfer under. Under block sales (D89) a transfer pays one sale, so there is one `sale` line for
//! the whole amount, `trial_fee` when what was sold was a trial (spec 040 FR-015); Feature 039 adds
//! `usage` and `adjustment` lines, and the
//! lines must still sum to the amount (SC-004).
//!
//! # Where it is published
//!
//! On the payee account's money topic — or, for an account a seller workspace owns, on
//! `workspace/{id}` INSTEAD. A workspace-owned account has no endpoint of its own (spec 034 FR-019)
//! and its money topic is heard only by its workspace's endpoints, which also own the workspace
//! topic: writing both would post every workspace endpoint each transfer twice, under two event ids,
//! which no consumer deduping on the body's `id` could tell apart from two transfers. One row on the
//! workspace topic is the spec's "reaches the workspace topic once per transfer".
//!
//! # Private
//!
//! It names an account and money. `PublicProjection::ever_now_defaults` classifies it with an empty
//! allowlist, so the credential-free stream carries the envelope and nothing else (FR-021).

use ever_now_core::{MoneyCommand, PendingEvent, PlatformEntity};
use ever_now_db::outbox::OutboxWriter;
use ever_now_plugin_auction::{MANIFEST as AUCTION, store};
use sqlx::PgConnection;
use time::OffsetDateTime;

/// The event type.
pub const PAYOUT_PAID: &str = "payout.paid";
/// The `schema_version` it is written at (spec 033 FR-002).
pub const PAYOUT_SCHEMA_VERSION: u32 = 1;

/// One line of a payout: what part of the amount paid for what.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayoutLine {
    /// The sold slot this line pays for, or `None` for a line that pays for no slot.
    pub slot_id: Option<String>,
    /// The sale (`time.slot_won.sale`), with `slot_id`.
    pub sale: Option<String>,
    /// `sale` | `trial_fee` | `usage` | `adjustment` | `refund_clawback`.
    pub kind: &'static str,
    /// Minutes, for a `usage` line (Feature 039); `None` otherwise.
    pub minutes: Option<i64>,
    /// What this line pays, in the payout's currency's minor units.
    pub amount_minor: i64,
}

impl PayoutLine {
    fn data(&self) -> serde_json::Value {
        serde_json::json!({
            "slot_id": self.slot_id,
            "sale": self.sale,
            "kind": self.kind,
            "minutes": self.minutes,
            "amount_minor": self.amount_minor,
        })
    }
}

/// A transfer the rail accepted, as `payout.paid` states it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Payout {
    /// The `money.transferred` ledger entry's id — the `id` `/v1/seller-workspace/payouts` lists.
    pub payout_id: String,
    /// The merchant of record (D66).
    pub platform_entity: String,
    /// The account the transfer paid (whose `seller:{handle}` position it discharged).
    pub payee_account: String,
    /// The seller workspace that owns that account, if any.
    pub workspace_id: Option<String>,
    /// The whole transfer.
    pub amount_minor: i64,
    /// ISO 4217.
    pub currency: &'static str,
    /// When the rail accepted it: the recording transaction's clock.
    pub paid_at: OffsetDateTime,
    /// What it paid for; they sum to `amount_minor`.
    pub lines: Vec<PayoutLine>,
}

impl Payout {
    /// The one topic it is published on — see the module documentation.
    #[must_use]
    pub fn topic(&self) -> String {
        match &self.workspace_id {
            Some(workspace) => format!("workspace/{workspace}"),
            None => format!("money/{}", self.payee_account),
        }
    }

    /// The event's body.
    #[must_use]
    pub fn data(&self) -> serde_json::Value {
        serde_json::json!({
            "schema_version": PAYOUT_SCHEMA_VERSION,
            "payout_id": self.payout_id,
            "platform_entity": self.platform_entity,
            "payee_account": self.payee_account,
            "workspace_id": self.workspace_id,
            "amount_minor": self.amount_minor,
            "currency": self.currency,
            "paid_at": self
                .paid_at
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap_or_default(),
            "lines": self.lines.iter().map(PayoutLine::data).collect::<Vec<_>>(),
        })
    }
}

/// The payout a transfer the rail just accepted made, or `None` when `command` is not a transfer.
///
/// The payee is resolved exactly as the dispatcher resolved it before calling the rail
/// (`rail::resolve_payee`): a handle names the account that holds it; an account id with no account
/// row is still that account — the dispatcher paid it as one — so the payout is published to its
/// money topic, with no workspace. A handle nobody holds never reaches the rail
/// (the dispatcher refuses it as a guest), so there is no accepted transfer to announce for one.
///
/// `entry_id` is the transfer's `money.transferred` entry; `plugin` the plugin that booked it.
///
/// # Errors
/// [`sqlx::Error`] on storage failure.
pub async fn transferred(
    conn: &mut PgConnection,
    plugin: &str,
    entry_id: i64,
    entity: &PlatformEntity,
    command: &MoneyCommand,
) -> Result<Option<Payout>, sqlx::Error> {
    let MoneyCommand::Transfer {
        payee,
        amount,
        source_capture,
        ..
    } = command
    else {
        return Ok(None);
    };
    // The payee is the seller's handle as the auction books it (`seller:{handle}`), or an account
    // id; the dispatcher resolved it the same way before it called the rail.
    let by_id = ever_now_core::AccountId::from_string(payee).is_ok();
    let holder: Option<(String, Option<String>)> = if by_id {
        sqlx::query_as("SELECT id, workspace_id FROM account WHERE id = $1")
    } else {
        sqlx::query_as("SELECT id, workspace_id FROM account WHERE handle = $1")
    }
    .bind(payee)
    .fetch_optional(&mut *conn)
    .await?;
    let (payee_account, workspace_id) = match holder {
        Some(found) => found,
        None if by_id => (payee.clone(), None),
        None => return Ok(None),
    };
    let slot_id = if plugin == AUCTION.id.as_str() {
        store::slot_of_capture(conn, source_capture)
            .await
            .map_err(|error| sqlx::Error::Protocol(error.to_string()))?
    } else {
        None
    };
    let trial = store::trial_of_capture(conn, source_capture)
        .await
        .map_err(|error| sqlx::Error::Protocol(error.to_string()))?;
    let line = match slot_id {
        Some(slot_id) => PayoutLine {
            slot_id: Some(slot_id),
            sale: Some(source_capture.clone()),
            kind: if trial.is_some() { "trial_fee" } else { "sale" },
            minutes: None,
            amount_minor: amount.minor(),
        },
        None => PayoutLine {
            slot_id: None,
            sale: None,
            kind: "adjustment",
            minutes: None,
            amount_minor: amount.minor(),
        },
    };
    let paid_at: OffsetDateTime = sqlx::query_scalar("SELECT now()")
        .fetch_one(&mut *conn)
        .await?;
    Ok(Some(Payout {
        payout_id: entry_id.to_string(),
        platform_entity: entity.as_str().to_owned(),
        payee_account,
        workspace_id,
        amount_minor: amount.minor(),
        currency: amount.currency().code(),
        paid_at,
        lines: vec![line],
    }))
}

/// Writes `payout.paid`, inside the caller's transaction.
///
/// # Errors
/// [`sqlx::Error`] on storage failure.
pub async fn publish(tx: &mut PgConnection, payout: &Payout) -> Result<(), sqlx::Error> {
    OutboxWriter::append(
        tx,
        &PendingEvent::new(payout.topic(), PAYOUT_PAID, payout.data()),
    )
    .await
    .map(|_| ())
    .map_err(|error| sqlx::Error::Protocol(error.to_string()))
}

/// Whether a `payout.paid` body's lines sum to its amount, to the cent (FR-016, SC-004). The
/// worker composes them so; this is the check a consumer, and the tests, hold every body to.
#[must_use]
pub fn lines_reconcile(data: &serde_json::Value) -> bool {
    let Some(amount) = data.get("amount_minor").and_then(serde_json::Value::as_i64) else {
        return false;
    };
    let Some(lines) = data.get("lines").and_then(serde_json::Value::as_array) else {
        return false;
    };
    let mut sum: i64 = 0;
    for line in lines {
        let Some(minor) = line.get("amount_minor").and_then(serde_json::Value::as_i64) else {
            return false;
        };
        let Some(next) = sum.checked_add(minor) else {
            return false;
        };
        sum = next;
    }
    !lines.is_empty() && sum == amount
}

#[cfg(test)]
mod tests {
    use super::lines_reconcile;

    #[test]
    fn lines_reconcile_only_when_they_sum_to_the_amount() {
        let paid = serde_json::json!({
            "amount_minor": 5_700,
            "lines": [{ "amount_minor": 5_000 }, { "amount_minor": 700 }],
        });
        assert!(lines_reconcile(&paid));
        // The control: a line dropped, a line added, no lines at all.
        let mut short = paid.clone();
        short["lines"] = serde_json::json!([{ "amount_minor": 5_000 }]);
        assert!(!lines_reconcile(&short));
        let mut long = paid.clone();
        long["lines"] = serde_json::json!([{ "amount_minor": 5_700 }, { "amount_minor": 1 }]);
        assert!(!lines_reconcile(&long));
        let mut none = paid;
        none["lines"] = serde_json::json!([]);
        none["amount_minor"] = serde_json::json!(0);
        assert!(!lines_reconcile(&none));
    }
}
