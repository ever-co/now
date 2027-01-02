// SPDX-License-Identifier: Apache-2.0
//! Notification fan-out. A plugin by ruling D21, wired per D13.
//!
//! D13's architecture, first consumer: the fan-out **subscribes to the same transactional outbox
//! as the realtime layer** — one committed event, many surfaces. This plugin turns the events
//! that name a PERSON into mail for that person; the SSE dispatcher beside it feeds the pages.
//! Same stream, separate markers (`p_notify.done` vs `dispatched_at`), because "the page saw it"
//! and "the person was told" are different facts.
//!
//! Mail is DATA here (the auth flow's stance): rows in `mail_outbox`, written in the same
//! transaction as the claim. `ever-now-plugin-mail-resend` drains that table later; nothing in this
//! plugin changes when a provider is switched on.
//!
//! # Two markers, two questions
//!
//! `p_notify.done` is keyed on the **outbox row** and bounds the pass's work.
//! `p_notify.notification` is keyed on the **source fact and the recipient** (019 FR-004) and
//! bounds what a person receives. The second exists because the first cannot answer the question
//! that matters: a domain fact re-emitted into the outbox is a new row with a new id, `done` is
//! empty for it, and without a second key the same person is told the same thing twice. The
//! control for that lives in `tests/notify.rs`.
//!
//! # Nothing here says money moved without a fact that says so
//!
//! Every money-state sentence in this plugin comes from
//! [`ever_now_core::MoneyPosition::line`], built from the movement's `ever_now_rail_call` row. See
//! `crates/core/src/money_position.rs` for why the vocabulary lives there.
//!
//! # Who gets told what
//!
//! The enabled set is [`catalogue::CATALOGUE`], and it is the ONLY way a workflow is enabled
//! (019 FR-001). Recipients resolve through accounts only: a buyer is an account ULID when
//! authed, a seller's handle maps through `account_by_handle`. A guest bidder has no address —
//! that mail simply does not exist, which is honest, because nobody consented to it.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod catalogue;
pub mod relay;
pub mod templates;

use ever_now_auth::{Account, account_by_handle, account_by_id};
use ever_now_core::{Currency, EverNowError, Money, MoneyPosition, Result, ReturnKind};
use ever_now_plugin_api::{
    Capability, Migration, MigrationSet, Plugin, PluginContext, PluginManifest, PluginResult,
    Registrar, Registration,
};
use sqlx::{PgConnection, Row};

use crate::catalogue::{Entry, Role};
use crate::templates::Mail;

/// This plugin's compile-time identity.
pub static MANIFEST: PluginManifest = PluginManifest {
    id: ever_now_plugin_api::PluginId::new("notify"),
    name: "Notify",
    version: "0.2.0",
    description: "Turns committed events into mail for the people they name (D13).",
    capabilities: &[Capability::DbOwnSchema],
};

/// The migration set this plugin owns (D70).
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 20_260_831_020_000,
        name: "notify_schema",
        sql: include_str!("../migrations/20260831020000_notify_schema.sql"),
    },
    Migration {
        version: 20_260_903_150_000,
        name: "notification_identity_and_relay",
        sql: include_str!("../migrations/20260903150000_notification_identity_and_relay.sql"),
    },
];

/// The notify plugin.
#[derive(Debug, Default)]
pub struct NotifyPlugin;

impl NotifyPlugin {
    /// Builds the plugin.
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

#[async_trait::async_trait]
impl Plugin for NotifyPlugin {
    fn manifest(&self) -> &'static PluginManifest {
        &MANIFEST
    }

    fn migrations(&self) -> Option<MigrationSet> {
        Some(MigrationSet {
            schema: "p_notify",
            migrations: MIGRATIONS,
        })
    }

    async fn init(&self, _cx: &PluginContext) -> PluginResult<()> {
        Ok(())
    }

    fn register(&self, _registrar: &mut Registrar<'_>) -> PluginResult<Vec<Registration>> {
        Ok(vec![])
    }
}

pub(crate) fn upstream(error: impl core::fmt::Display) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

/// Minor units as display money — the one formatter, in `ever-now-core`.
///
/// Kept as a function here because callers outside this crate use it, and because deleting a
/// public name is a removal. It delegates now instead of holding a second copy of the digit
/// arithmetic.
#[must_use]
pub fn money(minor: i64, currency: &str) -> String {
    let currency = Currency::from_code(currency).unwrap_or(Currency::Usd);
    Money::from_minor(minor, currency).to_display()
}

/// One mail, addressed and keyed, before it is written.
struct Addressed {
    entry: &'static Entry,
    /// The domain fact this is about (019 FR-004's `source_event_id`).
    source_key: String,
    recipient: String,
    mail: Mail,
}

/// Writes one addressed mail, unless this exact notification already exists.
///
/// The `notification` INSERT is the arbiter, not a prior read: `ON CONFLICT DO NOTHING` returning
/// no row means somebody already told this person about this fact, and the mail is not written.
async fn deliver(conn: &mut PgConnection, outbox_id: &str, addressed: &Addressed) -> Result<bool> {
    let claimed = sqlx::query(
        "INSERT INTO p_notify.notification
             (catalogue_version, entry_id, source_key, audience_role, recipient, outbox_id)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT DO NOTHING
         RETURNING recipient",
    )
    .bind(catalogue::CATALOGUE_VERSION)
    .bind(addressed.entry.id)
    .bind(&addressed.source_key)
    .bind(addressed.entry.role.token())
    .bind(&addressed.recipient)
    .bind(outbox_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    if claimed.is_none() {
        return Ok(false);
    }
    let mail_id: i64 = sqlx::query_scalar(
        "INSERT INTO mail_outbox (to_email, subject, body) VALUES ($1, $2, $3) RETURNING id",
    )
    .bind(&addressed.recipient)
    .bind(&addressed.mail.subject)
    .bind(&addressed.mail.body)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)?;
    sqlx::query(
        "UPDATE p_notify.notification SET mail_id = $6
          WHERE catalogue_version = $1 AND entry_id = $2 AND source_key = $3
            AND audience_role = $4 AND recipient = $5",
    )
    .bind(catalogue::CATALOGUE_VERSION)
    .bind(addressed.entry.id)
    .bind(&addressed.source_key)
    .bind(addressed.entry.role.token())
    .bind(&addressed.recipient)
    .bind(mail_id)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(true)
}

fn str_field<'a>(data: &'a serde_json::Value, key: &str) -> Option<&'a str> {
    data.get(key).and_then(serde_json::Value::as_str)
}

fn i64_field(data: &serde_json::Value, key: &str) -> Option<i64> {
    data.get(key).and_then(serde_json::Value::as_i64)
}

fn charged_of(data: &serde_json::Value, key: &str) -> Money {
    let currency = str_field(data, "currency")
        .and_then(|code| Currency::from_code(code).ok())
        .unwrap_or(Currency::Usd);
    Money::from_minor(i64_field(data, key).unwrap_or(0), currency)
}

fn slot_line(data: &serde_json::Value, pointer: &str) -> String {
    let start = data
        .pointer(&format!("{pointer}/start"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("?");
    let end = data
        .pointer(&format!("{pointer}/end"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("?");
    templates::slot_line(start, end)
}

/// The block a case or a message is about: its hours, or the slot's id for an event queued before
/// its payload carried them.
fn block_named(data: &serde_json::Value, slot_id: &str) -> String {
    if data
        .get("slot_window")
        .is_some_and(serde_json::Value::is_object)
    {
        return slot_line(data, "/slot_window");
    }
    slot_id.to_owned()
}

/// The same booking as a mail calls it: by its hours where it is used over weeks.
fn sold<'a>(data: &serde_json::Value, slot: &'a str) -> templates::Sold<'a> {
    templates::Sold {
        slot,
        pool_minutes: i64_field(data, "pool_minutes"),
    }
}

/// The entry for a role, or nothing — a role this build has not enabled writes no mail.
fn entry_for(event_type: &str, role: Role) -> Option<&'static Entry> {
    catalogue::entry(event_type, role)
}

async fn account_for(conn: &mut PgConnection, role: Role, who: &str) -> Result<Option<Account>> {
    match role {
        Role::Seller => account_by_handle(conn, who).await,
        Role::Buyer | Role::DisplacedBidder | Role::Payer | Role::ConnectionOwner => {
            account_by_id(conn, who).await
        }
    }
}

/// The Gauzy connector stopped: its connector user's token is no longer accepted (spec 041
/// FR-011). The mail goes to whoever can reconnect it — a workspace's owner and admins, or the
/// seller that connected its own feed.
///
/// Keyed on the connection and the instant it entered the state, so one stoppage mails once however
/// many times the event is carried, and a later stoppage after a reconnect mails again.
async fn gauzy_needs_credentials(
    conn: &mut PgConnection,
    web_url: &str,
    data: &serde_json::Value,
) -> Result<Vec<Addressed>> {
    let mut out = Vec::new();
    let (Some(connection), Some(since)) =
        (str_field(data, "connection_id"), str_field(data, "since"))
    else {
        return Ok(out);
    };
    let Some(entry) = entry_for("gauzy.needs_credentials", Role::ConnectionOwner) else {
        return Ok(out);
    };
    let (recipients, workspace) = match (
        str_field(data, "workspace_id"),
        str_field(data, "account_id"),
    ) {
        (Some(workspace), _) => (
            ever_now_auth::workspace::manager_recipients(conn, workspace).await?,
            true,
        ),
        (None, Some(account)) => match account_for(conn, Role::ConnectionOwner, account).await? {
            Some(account) => (recipients(conn, &account).await?, false),
            None => return Ok(out),
        },
        (None, None) => return Ok(out),
    };
    let api_url = str_field(data, "api_url").unwrap_or("your Gauzy");
    for recipient in recipients {
        out.push(Addressed {
            entry,
            source_key: format!("{connection}:{since}"),
            recipient,
            mail: templates::gauzy_needs_credentials(entry, api_url, workspace, web_url),
        });
    }
    Ok(out)
}

/// N11 — a purchased block will not happen. Both parties, one fact, two different sentences.
///
/// Silent without the slot's window (a body queued before the event carried it) and for a `why` this
/// build does not know: a mail that cannot name the hour, or names the wrong reason, is worse than
/// none.
async fn slot_cancelled(
    conn: &mut PgConnection,
    web_url: &str,
    event_type: &str,
    data: &serde_json::Value,
) -> Result<Vec<Addressed>> {
    let mut out = Vec::new();
    let (Some(seller), Some(buyer), Some(slot_id)) = (
        str_field(data, "seller"),
        str_field(data, "buyer"),
        str_field(data, "slot"),
    ) else {
        return Ok(out);
    };
    if data.get("slot_window").is_none() {
        return Ok(out);
    }
    let why = match str_field(data, "why") {
        Some("buyer_cancelled") => templates::Cancelled::ByBuyer,
        Some("capture_declined") => templates::Cancelled::PaymentDeclined,
        Some("seller_cancelled") => templates::Cancelled::TrialBySeller,
        _ => return Ok(out),
    };
    let slot = slot_line(data, "/slot_window");
    let charged = charged_of(data, "charged_minor");
    // Read back rather than trust the event, as the refund lane does: the event says the refund was
    // booked, the row says where it is now.
    let refund = match (why, str_field(data, "movement_key")) {
        (templates::Cancelled::PaymentDeclined, _) | (_, None) => MoneyPosition::Unknown,
        (_, Some(key)) => ever_now_db::rail_calls::position(conn, key)
            .await
            .map_err(upstream)?,
    };
    for (role, who) in [(Role::Seller, seller), (Role::Buyer, buyer)] {
        let Some(entry) = entry_for(event_type, role) else {
            continue;
        };
        let Some(account) = account_for(conn, role, who).await? else {
            continue;
        };
        let money_state = match (why, role) {
            (templates::Cancelled::PaymentDeclined, _) => {
                templates::payment_declined(role, charged)
            }
            (_, Role::Seller) => refund.counterparty_refund_line(charged),
            _ => refund.line(ReturnKind::Refund, charged),
        };
        let mail = match role {
            Role::Seller => templates::slot_cancelled_for_seller(
                entry,
                sold(data, &slot),
                why,
                &money_state,
                web_url,
            ),
            _ => templates::slot_cancelled_for_buyer(
                entry,
                seller,
                sold(data, &slot),
                why,
                &money_state,
                web_url,
            ),
        };
        for recipient in recipients(conn, &account).await? {
            out.push(Addressed {
                entry,
                // One slot is cancelled at most once: the cancellation and the void both close
                // its gate under the row lock.
                source_key: slot_id.to_owned(),
                recipient,
                mail: name_account(&account, mail.clone()),
            });
        }
    }
    Ok(out)
}

/// A trial application moved (spec 040): the seller is told about a request, and the applicant about
/// the answer.
///
/// Keyed on the application and the event, so an approval that is answered twice mails once.
async fn trial_application(
    conn: &mut PgConnection,
    web_url: &str,
    event_type: &str,
    data: &serde_json::Value,
) -> Result<Vec<Addressed>> {
    let mut out = Vec::new();
    let (Some(application), Some(seller), Some(buyer), Some(hours)) = (
        str_field(data, "application_id"),
        str_field(data, "seller_handle"),
        str_field(data, "buyer"),
        i64_field(data, "hours"),
    ) else {
        return Ok(out);
    };
    let (role, who) = match event_type {
        "trial.applied" => (Role::Seller, seller),
        _ => (Role::Buyer, buyer),
    };
    let (Some(entry), Some(account)) = (
        entry_for(event_type, role),
        account_for(conn, role, who).await?,
    ) else {
        return Ok(out);
    };
    let mail = match event_type {
        "trial.applied" => {
            let from = str_field(data, "work_email").unwrap_or("Somebody");
            let desk = str_field(data, "workspace_id").map_or_else(
                || "/dashboard?view=sales".to_owned(),
                |workspace| format!("/dashboard/workspace?w={workspace}"),
            );
            templates::trial_requested(entry, from, hours, &format!("{web_url}{desk}"))
        }
        "trial.approved" => {
            let (Some(fee), Some(pay_by)) = (data.get("fee"), str_field(data, "pay_by")) else {
                return Ok(out);
            };
            let terms = templates::TrialApproved {
                seller,
                hours,
                valid_days: i64_field(data, "valid_days"),
                fee: charged_of(fee, "amount_minor"),
                pay_by: &ever_now_core::utc_stamp(pay_by),
                pay_url: &format!("{web_url}/pay/trial?application={application}"),
            };
            templates::trial_approved(entry, &terms)
        }
        _ => templates::trial_declined(entry, seller, str_field(data, "reason"), web_url),
    };
    for recipient in recipients(conn, &account).await? {
        out.push(Addressed {
            entry,
            source_key: format!("{application}:{event_type}"),
            recipient,
            mail: name_account(&account, mail.clone()),
        });
    }
    Ok(out)
}

/// Every mailbox one notification about `account` goes to (spec 034 FR-046).
///
/// A person: their own address, exactly as before. A seller account a workspace owns has no
/// mailbox, so its seller-side mail goes to the workspace's owner and admins — never to a missing
/// address, so no `mail_outbox` row is ever written without one (FR-007).
async fn recipients(conn: &mut PgConnection, account: &Account) -> Result<Vec<String>> {
    ever_now_auth::workspace::seller_recipients(conn, account).await
}

/// Names the seller account a mail is about when it goes to a workspace's people (spec 034
/// FR-046): an owner with thirty accounts must be able to tell which one sold. A person's own mail
/// is returned untouched.
fn name_account(account: &Account, mail: templates::Mail) -> templates::Mail {
    if !account.is_workspace_owned() {
        return mail;
    }
    let who = account
        .handle
        .as_deref()
        .map_or_else(|| account.id.clone(), |handle| format!("@{handle}"));
    templates::Mail {
        subject: format!("[{who}] {}", mail.subject),
        body: format!(
            "This is about {who}, a seller account of your workspace.\n\n{}",
            mail.body
        ),
    }
}

/// Builds every mail one committed event owes.
#[expect(
    clippy::too_many_lines,
    reason = "one arm per catalogue event type; splitting them hides the table this mirrors"
)]
async fn addressed_for(
    conn: &mut PgConnection,
    web_url: &str,
    event_type: &str,
    data: &serde_json::Value,
) -> Result<Vec<Addressed>> {
    let mut out = Vec::new();
    match event_type {
        "gauzy.needs_credentials" => {
            out.extend(gauzy_needs_credentials(conn, web_url, data).await?);
        }
        "trial.applied" | "trial.approved" | "trial.declined" => {
            out.extend(trial_application(conn, web_url, event_type, data).await?);
        }
        "time.slot_won" => {
            let (Some(seller), Some(buyer)) = (str_field(data, "seller"), str_field(data, "buyer"))
            else {
                return Ok(out);
            };
            // The sale id: one sale, however many times the event is carried. Both emit
            // sites publish "sale" (the capture reference); "auction" is the older key that
            // only the auction-close site ever set, kept as a fallback so an event already
            // queued under it still dedupes to the same fact instead of re-mailing.
            //
            // Falling through to `return` when NEITHER exists is deliberate and it is also
            // how the buy-now lane came to mail nobody at all: a missing key is silence, and
            // silence from a notification lane is indistinguishable from success. The engine
            // now always sets one, and `a_buy_now_sale_tells_both_sides` is the control that
            // fails if it ever stops.
            let Some(source_key) = str_field(data, "sale")
                .or_else(|| str_field(data, "auction"))
                .map(str::to_owned)
            else {
                return Ok(out);
            };
            let paid = charged_of(data, "amount_minor");
            let escrow = data
                .get("escrow")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let slot = slot_line(data, "/slot");
            // A trial (spec 040): its fee is no bid, and it has no refusal window to remind of.
            let trial = str_field(data, "trial_application_id").is_some();
            // Hours that are used over weeks (spec 039): the slot is when they can be used.
            let hours = i64_field(data, "pool_minutes");

            if let Some(entry) = entry_for(event_type, Role::Buyer)
                && let Some(account) = account_for(conn, Role::Buyer, buyer).await?
            {
                let mail = match (trial, hours) {
                    (true, Some(minutes)) => {
                        templates::trial_hours_booked(entry, seller, minutes, &slot, paid, web_url)
                    }
                    (true, None) => templates::trial_booked(entry, seller, &slot, paid, web_url),
                    (false, Some(minutes)) => {
                        templates::hours_booked(entry, seller, minutes, &slot, paid, web_url)
                    }
                    (false, None) => templates::won(entry, seller, &slot, paid, escrow, web_url),
                };
                for recipient in recipients(conn, &account).await? {
                    out.push(Addressed {
                        entry,
                        source_key: source_key.clone(),
                        recipient,
                        mail: name_account(&account, mail.clone()),
                    });
                }
            }
            if let Some(entry) = entry_for(event_type, Role::Seller)
                && let Some(account) = account_for(conn, Role::Seller, seller).await?
            {
                let mail = match (trial, hours) {
                    (true, Some(minutes)) => {
                        templates::trial_hours_sold(entry, minutes, &slot, paid, web_url)
                    }
                    (true, None) => templates::trial_sold(entry, &slot, paid, web_url),
                    (false, Some(minutes)) => {
                        templates::hours_sold(entry, minutes, &slot, paid, web_url)
                    }
                    (false, None) => templates::sold(entry, &slot, paid, web_url),
                };
                for recipient in recipients(conn, &account).await? {
                    out.push(Addressed {
                        entry,
                        source_key: source_key.clone(),
                        recipient,
                        mail: name_account(&account, mail.clone()),
                    });
                }
            }
        }

        // N2 — the rank claim, told to the person who paid for it.
        //
        // One entry, not two. N21 — telling a seller a new claim displaced them — cannot be built
        // from this event: the payload carries no displaced party, by design, and inventing one
        // from the board would be a read of live state at mail time rather than the fact that was
        // committed. Naming that here rather than shipping half of it silently, which is the trap
        // `docs/architecture/notifications.md` §5.3 records for N20.
        "rank.claimed" => {
            let Some(seller) = str_field(data, "seller") else {
                return Ok(out);
            };
            // The dedupe key, and `at` is in it deliberately.
            //
            // 019 FR-004 keys on the domain FACT, so that one fact re-emitted into the outbox does
            // not tell the same person twice. The tempting key here is the board row a claim
            // bought — seller, tag, market, locale, day — because that is the row's primary key
            // and a top-up UPDATES it rather than adding another.
            //
            // 🔑 That would be wrong, and quietly. A top-up is a SECOND PURCHASE: more money,
            // captured immediately, non-refundable. Keyed on the row, the first claim of the day
            // mails and every top-up after it is silently deduped — a payer spending again and
            // hearing nothing, which is the exact silence this entry exists to end.
            //
            // `at` is the instant the claim row and the tenure row were stamped with, carried in
            // the payload rather than read now, so two purchases differ and one fact re-emitted
            // does not. A replayed idempotency key never reaches here at all: `place_claim`
            // returns the stored response and applies no effects, so there is no second event.
            let Some(day) = str_field(data, "day") else {
                return Ok(out);
            };
            let (Some(tag), Some(market)) = (str_field(data, "tag"), str_field(data, "market"))
            else {
                return Ok(out);
            };
            let Some(at) = str_field(data, "at") else {
                return Ok(out);
            };
            let locale = str_field(data, "locale").unwrap_or("");
            let source_key = format!("{seller}:{tag}:{market}:{locale}:{day}:{at}");

            let Some(entry) = entry_for(event_type, Role::Seller) else {
                return Ok(out);
            };
            let Some(account) = account_for(conn, Role::Seller, seller).await? else {
                return Ok(out);
            };
            let paid = charged_of(data, "amount_minor");
            let todays_total = charged_of(data, "total_today_minor");
            let first_claim = data
                .get("first_claim")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            for recipient in recipients(conn, &account).await? {
                out.push(Addressed {
                    entry,
                    source_key: source_key.clone(),
                    recipient,
                    mail: name_account(
                        &account,
                        templates::rank_claimed(
                            entry,
                            tag,
                            paid,
                            todays_total,
                            first_claim,
                            web_url,
                        ),
                    ),
                });
            }
        }

        // N10 — the block has ended. Both parties, one fact, two different sentences.
        "time.slot_ended" => {
            // A trial has no window to refuse it in (spec 040), and the window is what this mail is
            // about: both halves would name a deadline that is already over.
            if str_field(data, "trial_application_id").is_some() {
                return Ok(out);
            }
            let (Some(seller), Some(buyer)) = (str_field(data, "seller"), str_field(data, "buyer"))
            else {
                return Ok(out);
            };
            // The same sale identity `time.slot_won` publishes, so both mails about one sale
            // dedupe against the same fact. A missing key reads as "nothing I can dedupe" and
            // silently mails nobody — the failure the buy-now lane once had, which is why this
            // returns rather than inventing one.
            let Some(source_key) = str_field(data, "sale").map(str::to_owned) else {
                return Ok(out);
            };
            // The deadline is CARRIED, not recomputed. `refusal_closes_at` already publishes this
            // instant to every other surface; deriving it a second time here is how the mail and
            // the dashboard come to disagree about when a buyer's right ends. Without it there is
            // no mail worth sending, so its absence is silence rather than a vaguer sentence.
            let Some(closes) = str_field(data, "refusal_closes").map(ever_now_core::utc_stamp)
            else {
                return Ok(out);
            };
            let escrow = data
                .get("escrow")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let slot = slot_line(data, "/slot");
            let hours = i64_field(data, "pool_minutes");

            if let Some(entry) = entry_for(event_type, Role::Buyer)
                && let Some(account) = account_for(conn, Role::Buyer, buyer).await?
            {
                let mail = match (hours, str_field(data, "slot_id")) {
                    (Some(minutes), Some(slot_id)) => {
                        let hours_url = format!("{web_url}/dashboard/hours?purchase={slot_id}");
                        templates::hours_ended_for_buyer(
                            entry, seller, minutes, &closes, &hours_url,
                        )
                    }
                    _ => templates::block_ended_for_buyer(entry, seller, &slot, &closes, web_url),
                };
                for recipient in recipients(conn, &account).await? {
                    out.push(Addressed {
                        entry,
                        source_key: source_key.clone(),
                        recipient,
                        mail: name_account(&account, mail.clone()),
                    });
                }
            }
            if let Some(entry) = entry_for(event_type, Role::Seller)
                && let Some(account) = account_for(conn, Role::Seller, seller).await?
            {
                let mail = match hours {
                    Some(minutes) => templates::hours_ended_for_seller(entry, minutes, &closes),
                    None => templates::block_ended_for_seller(entry, &slot, &closes, escrow),
                };
                for recipient in recipients(conn, &account).await? {
                    out.push(Addressed {
                        entry,
                        source_key: source_key.clone(),
                        recipient,
                        mail: name_account(&account, mail.clone()),
                    });
                }
            }
        }

        "time.slot_cancelled" => {
            out.extend(slot_cancelled(conn, web_url, event_type, data).await?);
        }

        "auction.bid_leading" => {
            let Some(displaced) = data.get("displaced").filter(|value| !value.is_null()) else {
                return Ok(out);
            };
            let (Some(bidder), Some(movement_key)) = (
                str_field(displaced, "bidder"),
                str_field(displaced, "movement_key"),
            ) else {
                // A displacement recorded before the movement key existed. Silence beats a
                // sentence about money nothing can look up.
                return Ok(out);
            };
            let Some(entry) = entry_for(event_type, Role::DisplacedBidder) else {
                return Ok(out);
            };
            let Some(account) = account_for(conn, Role::DisplacedBidder, bidder).await? else {
                return Ok(out);
            };
            let seller = str_field(data, "seller").unwrap_or("?");
            let currency = str_field(data, "currency")
                .and_then(|code| Currency::from_code(code).ok())
                .unwrap_or(Currency::Usd);
            let charged = Money::from_minor(
                displaced
                    .get("charged_minor")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0),
                currency,
            );
            let kind = if movement_key.starts_with("money.hold_released|") {
                ReturnKind::HoldRelease
            } else {
                ReturnKind::Refund
            };
            let position = ever_now_db::rail_calls::position(conn, movement_key)
                .await
                .map_err(upstream)?;
            let next = i64_field(data, "minimum_next_bid_minor")
                .map(|minor| Money::from_minor(minor, currency));
            for recipient in recipients(conn, &account).await? {
                out.push(Addressed {
                    entry,
                    // The movement key identifies THIS displacement: a later bid displacing a later
                    // leader books a different movement, and the same leader displaced twice cannot
                    // happen (they are not the leader after the first).
                    source_key: movement_key.to_owned(),
                    recipient,
                    mail: name_account(
                        &account,
                        templates::outbid(
                            entry,
                            seller,
                            &position.line(kind, charged),
                            next,
                            web_url,
                        ),
                    ),
                });
            }
        }

        "slot.contact_exchange_ready" => {
            let (Some(seller), Some(buyer), Some(slot_id)) = (
                str_field(data, "seller"),
                str_field(data, "buyer"),
                str_field(data, "slot"),
            ) else {
                return Ok(out);
            };
            let slot = slot_line(data, "/slot_window");
            let sold = sold(data, &slot);
            let buyer_account = account_for(conn, Role::Buyer, buyer).await?;
            if let Some(entry) = entry_for(event_type, Role::Seller)
                && let Some(seller_account) = account_for(conn, Role::Seller, seller).await?
                && let Some(buyer_account) = buyer_account.as_ref()
            {
                for recipient in recipients(conn, &seller_account).await? {
                    out.push(Addressed {
                        entry,
                        source_key: slot_id.to_owned(),
                        recipient,
                        mail: name_account(
                            &seller_account,
                            templates::contact_for_seller(
                                entry,
                                sold,
                                buyer_account.email.as_deref().unwrap_or_default(),
                                buyer_account.handle.as_deref(),
                                web_url,
                            ),
                        ),
                    });
                }
            }
            if let Some(entry) = entry_for(event_type, Role::Buyer)
                && let Some(buyer_account) = buyer_account
            {
                for recipient in recipients(conn, &buyer_account).await? {
                    out.push(Addressed {
                        entry,
                        source_key: slot_id.to_owned(),
                        recipient,
                        mail: name_account(
                            &buyer_account,
                            templates::contact_for_buyer(entry, seller, sold, web_url),
                        ),
                    });
                }
            }
        }

        "money.refund_started" | "money.refund_settled" | "money.refund_failed" => {
            let (Some(payer), Some(movement_key)) =
                (str_field(data, "payer"), str_field(data, "movement_key"))
            else {
                return Ok(out);
            };
            let Some(entry) = entry_for(event_type, Role::Payer) else {
                return Ok(out);
            };
            let Some(account) = account_for(conn, Role::Payer, payer).await? else {
                return Ok(out);
            };
            let charged = charged_of(data, "amount_minor");
            // Read back rather than trust the event: the event says a fact happened, the row says
            // what the movement's position is NOW — which is what the reader is asking.
            let position = ever_now_db::rail_calls::position(conn, movement_key)
                .await
                .map_err(upstream)?;
            let headline = match event_type {
                "money.refund_settled" => "Your refund has arrived",
                "money.refund_failed" => "Your refund could not be returned",
                _ => "Your refund is on its way",
            };
            // ONE FACT, TWO ROWS (spec 033 FR-014, SC-003). A refund of a sold slot is written
            // twice — the payer's copy on `money/{payer}` and the seller's on `seller/{handle}`,
            // the same body — and this arm reads both, since both name the payer. The key is the
            // movement and the type, never the row: whichever copy this pass meets first claims the
            // notification, and the other finds it claimed, so the buyer gets one mail per refund
            // fact. Keyed on the outbox row, the buyer would be told everything twice.
            for recipient in recipients(conn, &account).await? {
                out.push(Addressed {
                    entry,
                    source_key: format!("{movement_key}#{event_type}"),
                    recipient,
                    mail: name_account(
                        &account,
                        templates::refund(
                            entry,
                            headline,
                            &position.line(ReturnKind::Refund, charged),
                            web_url,
                        ),
                    ),
                });
            }
        }

        "escrow.disputed" => {
            let (Some(seller), Some(slot_id)) =
                (str_field(data, "seller"), str_field(data, "slot"))
            else {
                return Ok(out);
            };
            let Some(entry) = entry_for(event_type, Role::Seller) else {
                return Ok(out);
            };
            let Some(account) = account_for(conn, Role::Seller, seller).await? else {
                return Ok(out);
            };
            // The slot IS the fact here, unlike the money lanes whose keys name a movement. A
            // second refusal on the same slot would dedupe against the first and mail nobody —
            // which is correct rather than lucky: `service::dispute_release` refuses unless the
            // gate is `pending`, and a resolved gate is `refunded` or `released`, so a slot cannot
            // be refused twice. The same reasoning covers `escrow.resolved` below, whose own guard
            // is `release_state == "disputed"`. If either guard is ever relaxed, this key must
            // grow the thing that distinguishes the two events.
            let block = block_named(data, slot_id);
            for recipient in recipients(conn, &account).await? {
                out.push(Addressed {
                    entry,
                    source_key: slot_id.to_owned(),
                    recipient,
                    mail: name_account(
                        &account,
                        templates::appeal_opened(entry, sold(data, &block), web_url),
                    ),
                });
            }
        }

        "escrow.resolved" => {
            let (Some(seller), Some(slot_id), Some(outcome)) = (
                str_field(data, "seller"),
                str_field(data, "slot"),
                str_field(data, "outcome"),
            ) else {
                return Ok(out);
            };
            let upheld = outcome == "refunded";
            // What goes back, which for hours paid out as they were used is not all that was charged.
            // A body queued before it said so is a block's, whose whole charge goes back.
            let returned = if data["refunded_minor"].is_null() {
                "charged_minor"
            } else {
                "refunded_minor"
            };
            let charged = charged_of(data, returned);
            // D97 §2 / D76 c.3: a ruling decides the RECORD. Where the money is, is the rail's
            // fact — so an upheld refusal reads the refund's movement here, exactly like the
            // outbid and refund lanes above, instead of asserting an outcome from the verdict.
            //
            // A dismissed refusal books nothing back to the buyer, so it has NO movement and asks
            // for none: the honest sentence is the absence of a refund, which the ruling itself
            // carries. That is the repair for copy that once said "the payment is released to the
            // seller on the ordinary schedule" — an arrival, from nothing, beside the words "the
            // ruling itself moves no money".
            let position = if upheld {
                match str_field(data, "movement_key") {
                    Some(key) => ever_now_db::rail_calls::position(conn, key)
                        .await
                        .map_err(upstream)?,
                    // An event queued before the payload carried the key. `Unknown` is the honest
                    // floor: it states the obligation and claims no arrival, which is all we know.
                    None => MoneyPosition::Unknown,
                }
            } else {
                MoneyPosition::Unknown
            };
            let block = block_named(data, slot_id);
            for role in [Role::Seller, Role::Buyer] {
                let who = match role {
                    Role::Seller => seller.to_owned(),
                    _ => match str_field(data, "buyer") {
                        Some(buyer) => buyer.to_owned(),
                        // Publishing no buyer is how N20's buyer half came to be enabled and
                        // silent. The emitter now always names them, and the control for that
                        // lives where a fixture cannot supply the field:
                        // `a_resolution_names_the_buyer_so_their_half_of_n20_can_fire` in
                        // `crates/plugins/auction/tests/engine.rs`.
                        None => continue,
                    },
                };
                // The two sides are not interchangeable: the buyer's line is about their own card,
                // the seller's is about their buyer's.
                let money_state = if upheld {
                    match role {
                        Role::Seller => position.counterparty_refund_line(charged),
                        _ => position.line(ReturnKind::Refund, charged),
                    }
                } else {
                    templates::no_refund_owed(role, charged)
                };
                if let Some(entry) = entry_for(event_type, role)
                    && let Some(account) = account_for(conn, role, &who).await?
                {
                    for recipient in recipients(conn, &account).await? {
                        out.push(Addressed {
                            entry,
                            source_key: slot_id.to_owned(),
                            recipient,
                            mail: name_account(
                                &account,
                                templates::appeal_ruled(
                                    entry,
                                    sold(data, &block),
                                    upheld,
                                    &money_state,
                                    web_url,
                                ),
                            ),
                        });
                    }
                }
            }
        }

        relay::RELAY_MESSAGE => {
            let Some(message_id) = str_field(data, "message_id") else {
                return Ok(out);
            };
            let Some(message) = relay::stored(conn, message_id).await? else {
                return Ok(out);
            };
            // The entry is chosen by WHO RECEIVES, which is the opposite side from the sender.
            let role = if message.sender_role == "buyer" {
                Role::Seller
            } else {
                Role::Buyer
            };
            let Some(entry) = entry_for(event_type, role) else {
                return Ok(out);
            };
            let Some(account) = account_by_id(conn, &message.recipient).await? else {
                return Ok(out);
            };
            let from = if message.sender_role == "buyer" {
                "the buyer"
            } else {
                "the seller"
            };
            let block = block_named(data, &message.slot_id);
            for recipient in recipients(conn, &account).await? {
                out.push(Addressed {
                    entry,
                    source_key: message_id.to_owned(),
                    recipient,
                    mail: name_account(
                        &account,
                        templates::relay(
                            entry,
                            from,
                            role,
                            sold(data, &block),
                            &message.body,
                            web_url,
                        ),
                    ),
                });
            }
        }

        _ => {}
    }
    Ok(out)
}

/// What one fan-out pass did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NotifyReport {
    /// Outbox events examined and marked done.
    pub handled: usize,
    /// Mails written.
    pub mailed: usize,
    /// Notifications this pass decided were already delivered to that person for that fact.
    pub deduped: usize,
}

/// One fan-out pass: take unhandled committed events, claim each one, write the mail it implies
/// — all in ONE transaction, so a crash re-tells rather than un-tells.
///
/// **The `done` INSERT is the claim, and it happens BEFORE the mail.** The select's
/// `LEFT JOIN … IS NULL` cannot be the arbiter under concurrency: in `READ COMMITTED` a pass
/// whose statement snapshot predates another pass's commit sees no marker for a row that other
/// pass has already finished — and its row lock is released by then, so `SKIP LOCKED` skips
/// nothing. The event is mailed twice. That is not theory: it made this plugin's own
/// exactly-once test fail in the push gate. Inserting the marker first turns the primary key into
/// the serialization point.
///
/// `p_notify.notification` is the second half of the same discipline, one level up: it stops the
/// same PERSON being told about the same FACT twice, however many outbox rows carry it.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure — the transaction rolls back whole.
pub async fn notify_pass(
    conn: &mut PgConnection,
    web_url: &str,
    batch: i64,
) -> Result<NotifyReport> {
    let mut tx = sqlx::Acquire::begin(&mut *conn).await.map_err(upstream)?;
    let rows = sqlx::query(
        "SELECT o.id, o.event_type, o.data FROM ever_now_outbox o
         LEFT JOIN p_notify.done d ON d.outbox_id = o.id
         WHERE d.outbox_id IS NULL
         ORDER BY o.id
         LIMIT $1
         FOR UPDATE OF o SKIP LOCKED",
    )
    .bind(batch)
    .fetch_all(&mut *tx)
    .await
    .map_err(upstream)?;

    let mut report = NotifyReport::default();
    for row in &rows {
        let id: String = row.try_get("id").map_err(upstream)?;
        let claimed =
            sqlx::query("INSERT INTO p_notify.done (outbox_id) VALUES ($1) ON CONFLICT DO NOTHING")
                .bind(&id)
                .execute(&mut *tx)
                .await
                .map_err(upstream)?;
        // Somebody else already owns this event. Skipping is the whole point: whoever inserted
        // the marker is the one that mails, and they may not have committed yet.
        if claimed.rows_affected() == 0 {
            continue;
        }
        let event_type: String = row.try_get("event_type").map_err(upstream)?;
        report.handled += 1;
        if !catalogue::handles(&event_type) {
            continue;
        }
        let data: serde_json::Value = row.try_get("data").map_err(upstream)?;
        for addressed in addressed_for(&mut tx, web_url, &event_type, &data).await? {
            if deliver(&mut tx, &id, &addressed).await? {
                report.mailed += 1;
            } else {
                report.deduped += 1;
            }
        }
    }
    tx.commit().await.map_err(upstream)?;
    if report.mailed > 0 || report.deduped > 0 {
        tracing::info!(
            handled = report.handled,
            mailed = report.mailed,
            deduped = report.deduped,
            "notify pass"
        );
    }
    Ok(report)
}

/// The money-state line for a displaced bid, for a surface that is not mail.
///
/// The dashboard's bids panel and the outbid mail must say the same thing, so they call the same
/// function. It lives here rather than in the API because the API is one of two callers, and a
/// sentence about money with two authors has two wordings within a month.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn displaced_money_line(
    conn: &mut PgConnection,
    movement_key: &str,
    charged: Money,
) -> Result<(MoneyPosition, String)> {
    let kind = if movement_key.starts_with("money.hold_released|") {
        ReturnKind::HoldRelease
    } else {
        ReturnKind::Refund
    };
    let position = ever_now_db::rail_calls::position(conn, movement_key)
        .await
        .map_err(upstream)?;
    Ok((position, position.line(kind, charged)))
}
