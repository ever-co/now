// SPDX-License-Identifier: Apache-2.0
//! The Ever Now relay (D86 §2): a channel between the two parties of a sale.
//!
//! # What the ruling asks for, and what this is
//!
//! D86 rules three things together: the buyer's email goes to the seller at settlement, the
//! buyer's handle is shown when they have one, **and** "a basic relay between seller and buyer
//! exists on Ever Now, for either side that prefers to use it. It is a channel, not the only channel."
//!
//! Consequence 5 is what shapes the design: a seller holding the buyer's address can press them
//! about a refusal off-platform and unlogged, so "anything dispute-related should be steered to
//! the relay even though direct email exists". A relay that only forwarded would leave nothing to
//! review. So a message is **stored first** and mailed second, and the mail says so.
//!
//! # This module never reads `p_auction`
//!
//! A slot belongs to the auction plugin and D21.1 forbids one plugin touching another's schema.
//! So the caller — `crates/api`, which is above both — resolves the thread out of the auction's
//! own store and hands it down as a [`Party`]. That is not a weaker check: the API resolves
//! `settled` from `ever_now_plugin_auction::settlement::contact_exchanged_at`, the same column the
//! address disclosure reads, so there is exactly one definition of "settled" in the product and
//! this module could not have a second opinion even if it wanted one.
//!
//! # One thread per slot, and no thread before settlement
//!
//! The parties met over a booking. A thread opened before the money settled would be a channel to
//! a stranger; a thread outliving its booking would be a messaging product nobody ruled.
//!
//! # The rate limit is per sender, not per thread
//!
//! Per thread, a seller with fifty buyers has fifty budgets. The abuse D86 consequence 4 guards
//! against — using the channel for anything but the engagement — is a property of the sender, so
//! the budget is too.

use ever_now_core::{EverNowError, PendingEvent, Result};
use ever_now_db::outbox::OutboxWriter;
use sqlx::{PgConnection, Row as _};
use time::{Duration, OffsetDateTime};
use ulid::Ulid;

use crate::upstream;

/// The outbox event a stored relay message publishes.
pub const RELAY_MESSAGE: &str = "slot.relay_message";

/// How many relay messages one account may send in [`RATE_WINDOW`].
///
/// A conversation about one booking is a handful of messages; twenty in an hour is not one side
/// of a conversation. Deliberately generous rather than tuned — no ruling sets a number, and the
/// thing that matters is that a number exists at all.
pub const RATE_LIMIT: i64 = 20;

/// The window [`RATE_LIMIT`] is measured over.
pub const RATE_WINDOW: Duration = Duration::hours(1);

/// The longest a message may be — the same bound the table's `CHECK` holds.
pub const MAX_BODY: usize = 4000;

/// Which side of a sale a party is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The account that bought the slot.
    Buyer,
    /// The handle that sold it.
    Seller,
}

impl Side {
    /// The stored token.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Buyer => "buyer",
            Self::Seller => "seller",
        }
    }

    /// The other side.
    #[must_use]
    pub const fn other(self) -> Self {
        match self {
            Self::Buyer => Self::Seller,
            Self::Seller => Self::Buyer,
        }
    }
}

/// One party's standing on one slot, resolved by the caller from the auction's own store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Party {
    /// The slot the thread belongs to.
    pub slot_id: String,
    /// The account writing or reading.
    pub account_id: String,
    /// Which side of the sale they are.
    pub side: Side,
    /// The counterparty's account id, when they have an account.
    pub counterparty: Option<String>,
    /// Whether the sale's contact exchange has happened (`p_auction.slot.contact_exchanged_at`).
    pub settled: bool,
    /// When the sold block starts and ends: how the mail names the booking.
    pub window: (OffsetDateTime, OffsetDateTime),
    /// How many minutes were bought, when they are used over weeks: the window is no appointment then.
    pub pool_minutes: Option<i32>,
}

/// One message in a thread, as a party reads it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RelayMessage {
    /// The message's ULID.
    pub id: String,
    /// `buyer` or `seller` — never an account id: the counterparty's ULID is no more disclosed
    /// here than on the sales table (D86 consequence 1).
    pub from: String,
    /// The text.
    pub body: String,
    /// RFC3339.
    pub sent_at: String,
    /// Whether the reading party wrote it.
    pub mine: bool,
}

/// Why a relay message was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelayRefusal {
    /// The sale has not settled, so there is no thread yet (D86: contact belongs to the purchase).
    NotSettled,
    /// The body is empty or past [`MAX_BODY`].
    BadBody(String),
    /// The sender is past [`RATE_LIMIT`] for [`RATE_WINDOW`].
    RateLimited,
    /// The counterparty has no account this deployment can address.
    NoCounterparty,
}

impl RelayRefusal {
    /// The sentence the caller is shown — written for the person, as every refusal here is.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::NotSettled => {
                "the payment for this booking has not settled yet, so there is no thread to write \
                 in. We will mail you both when it does"
                    .to_owned()
            }
            Self::BadBody(why) => why.clone(),
            // "relay message" is what this module is CALLED, not what the sender thinks they
            // sent. On the dashboard the control says "Message them through Ever Now", so the
            // refusal says message too — a person told they have hit a limit on a thing they
            // have never heard of cannot tell whether they did something wrong.
            Self::RateLimited => format!(
                "you have sent {RATE_LIMIT} messages in the last hour, which is the limit. Try \
                 again a little later"
            ),
            Self::NoCounterparty => {
                "there is no Ever Now account on the other side of this booking to deliver a message \
                 to. Use the email address on the booking instead"
                    .to_owned()
            }
        }
    }
}

impl From<RelayRefusal> for EverNowError {
    fn from(refusal: RelayRefusal) -> Self {
        Self::invalid(refusal.message())
    }
}

/// Posts one message into a slot's thread.
///
/// Stores it, then publishes [`RELAY_MESSAGE`] into the outbox **in the same transaction**, so
/// the mail is the fan-out's business and cannot exist without the record. The fan-out's own
/// per-recipient key makes a redelivery harmless.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure. A refusal is `Ok(Err(..))`, not an error: it is an
/// answer to the caller, not a fault.
pub async fn send(
    conn: &mut PgConnection,
    party: &Party,
    body: &str,
    now: OffsetDateTime,
) -> Result<core::result::Result<RelayMessage, RelayRefusal>> {
    let text = body.trim();
    if text.is_empty() {
        return Ok(Err(RelayRefusal::BadBody(
            "write something first: an empty message is not sent".to_owned(),
        )));
    }
    if text.chars().count() > MAX_BODY {
        return Ok(Err(RelayRefusal::BadBody(format!(
            "that is too long: a message can be up to {MAX_BODY} characters"
        ))));
    }
    if !party.settled {
        return Ok(Err(RelayRefusal::NotSettled));
    }
    let Some(recipient) = party.counterparty.clone() else {
        return Ok(Err(RelayRefusal::NoCounterparty));
    };

    let mut tx = sqlx::Acquire::begin(&mut *conn).await.map_err(upstream)?;
    // Counted inside the transaction that writes, so two concurrent sends cannot both read a
    // budget of one and both spend it.
    let recent: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM p_notify.relay_message WHERE sender = $1 AND created_at > $2",
    )
    .bind(&party.account_id)
    .bind(now - RATE_WINDOW)
    .fetch_one(&mut *tx)
    .await
    .map_err(upstream)?;
    if recent >= RATE_LIMIT {
        return Ok(Err(RelayRefusal::RateLimited));
    }

    let id = Ulid::new().to_string();
    sqlx::query(
        "INSERT INTO p_notify.relay_message
             (id, slot_id, sender, sender_role, recipient, body, created_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(&id)
    .bind(&party.slot_id)
    .bind(&party.account_id)
    .bind(party.side.token())
    .bind(&recipient)
    .bind(text)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;

    // The event NAMES the message; it does not carry its text. The outbox is read by the realtime
    // dispatcher too, and one party's words to another are not a public fact. The fan-out re-reads
    // the body from the row it is about to mail.
    let mut data = serde_json::json!({
        "message_id": id,
        "slot": party.slot_id,
        "to_role": party.side.other().token(),
        "slot_window": { "start": rfc3339(party.window.0), "end": rfc3339(party.window.1) },
    });
    if let Some(minutes) = party.pool_minutes {
        data["pool_minutes"] = minutes.into();
    }
    let event = PendingEvent::new(format!("slot/{}", party.slot_id), RELAY_MESSAGE, data);
    OutboxWriter::append(&mut tx, &event)
        .await
        .map_err(upstream)?;
    tx.commit().await.map_err(upstream)?;

    Ok(Ok(RelayMessage {
        id,
        from: party.side.token().to_owned(),
        body: text.to_owned(),
        sent_at: rfc3339(now),
        mine: true,
    }))
}

/// The thread on one slot, as one of its parties may read it.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn read(conn: &mut PgConnection, party: &Party) -> Result<Vec<RelayMessage>> {
    let rows = sqlx::query(
        "SELECT id, sender, sender_role, body, created_at
           FROM p_notify.relay_message WHERE slot_id = $1 ORDER BY created_at, id",
    )
    .bind(&party.slot_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            let sender: String = row.try_get("sender").map_err(upstream)?;
            Ok(RelayMessage {
                id: row.try_get("id").map_err(upstream)?,
                from: row.try_get("sender_role").map_err(upstream)?,
                body: row.try_get("body").map_err(upstream)?,
                sent_at: rfc3339(row.try_get("created_at").map_err(upstream)?),
                mine: sender == party.account_id,
            })
        })
        .collect()
}

/// One stored message, for the fan-out that mails it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredMessage {
    /// The slot the thread belongs to.
    pub slot_id: String,
    /// `buyer` or `seller`.
    pub sender_role: String,
    /// The account the message is addressed to.
    pub recipient: String,
    /// The text.
    pub body: String,
}

/// Reads a stored message by id — the fan-out's source of truth for what to mail.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn stored(conn: &mut PgConnection, id: &str) -> Result<Option<StoredMessage>> {
    let row = sqlx::query(
        "SELECT slot_id, sender_role, recipient, body FROM p_notify.relay_message WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.map(|row| {
        Ok(StoredMessage {
            slot_id: row.try_get("slot_id").map_err(upstream)?,
            sender_role: row.try_get("sender_role").map_err(upstream)?,
            recipient: row.try_get("recipient").map_err(upstream)?,
            body: row.try_get("body").map_err(upstream)?,
        })
    })
    .transpose()
}

fn rfc3339(at: OffsetDateTime) -> String {
    at.format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}
