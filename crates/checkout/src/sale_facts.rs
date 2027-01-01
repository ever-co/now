// SPDX-License-Identifier: Apache-2.0
//! **The facts of a sale that live in other plugins' tables** (spec 033 FR-005, FR-012).
//!
//! `time.slot_won` version 2 tells an integrator who sold — the seller's kind, team, operator link
//! and workspace. The auction plugin publishes the event and knows none of that: the kind is the
//! profile's and the boards' (D54, D62), the team and the Ever Ops link are the profile's (specs
//! 030, 031), and the workspace is identity's (spec 034). A plugin that read those tables would be
//! the sibling edge T4 forbids.
//!
//! So the composition root fills them, here, onto the event the plugin already composed, **in the
//! same transaction and before the host applies it** (D13): the row that commits is the whole fact,
//! and there is no window in which a consumer can read half of it. Both binaries call this — the
//! API's direct buy-now lane, the booking (the API's webhook and the worker's sweep), the worker's
//! auction close and its `slot.started` job — which is why it sits in this crate, beside
//! [`crate::seller_kind`], whose precedence it reads.
//!
//! # What it never adds
//!
//! Anything about the buyer beyond the account id version 1 already carried (D86). The contact is disclosed when the capture succeeds, on
//! `slot.contact_exchange_ready`, and only through the workspace read-back; an outbox row is replayed
//! by `/v1/events` for as long as rows are kept, so nothing personal may be written into one. Not even
//! the buyer's handle: the seller's own console shows it only inside the contact, after the exchange,
//! and the event every endpoint keeps must not say more than the console does (spec 033).
//! The exchange event carries it instead.
//!
//! # A path that skips it
//!
//! publishes a version 2 row without these fields, which the version 2 schema refuses
//! (`contracts/events/time.slot_won.v2.schema.json` requires every one, `null` where unknown). The
//! catalogue test validates real rows from each path against it, so a forgotten call is a red test,
//! not a quiet gap in somebody's integration.

use ever_now_core::Result;
use ever_now_plugin_api::{Effect, Effects};
use ever_now_plugin_auction::engine::{SLOT_STARTED, SLOT_WON};
use ever_now_plugin_auction::listing::LISTING_UPDATED;
use ever_now_plugin_profiles::members::TEAM;
use ever_now_plugin_trials::{TRIAL_APPLIED, TRIAL_APPROVED, TRIAL_DECLINED, TRIAL_EXPIRED};
use serde_json::{Value, json};
use sqlx::PgConnection;

/// The trial events (spec 040 FR-010), which name the seller as a sale does.
const TRIAL_EVENTS: [&str; 4] = [TRIAL_APPLIED, TRIAL_APPROVED, TRIAL_DECLINED, TRIAL_EXPIRED];

/// What the seller's own records say about who sold.
struct Seller {
    workspace_id: Option<String>,
    managed_by: Option<String>,
    ever_ops_link: Option<Value>,
    provider_ref: Option<String>,
}

/// Fills the cross-plugin fields of every sale event in `effects`; every other effect passes
/// through untouched and in order.
///
/// # Errors
/// [`ever_now_core::EverNowError::Upstream`] when a store is unreachable — fatal, because the caller is
/// inside the money transaction and an event missing its facts must not commit beside the sale.
pub async fn fill(conn: &mut PgConnection, effects: Effects) -> Result<Effects> {
    let mut filled = Vec::with_capacity(effects.len());
    for effect in effects.as_slice() {
        let effect = match effect {
            Effect::Event(event) if event.event_type == SLOT_WON => {
                let mut event = event.clone();
                fill_sale(conn, &mut event.data).await?;
                Effect::Event(event)
            }
            Effect::Event(event) if event.event_type == SLOT_STARTED => {
                let mut event = event.clone();
                fill_start(conn, &mut event.data).await?;
                Effect::Event(event)
            }
            Effect::Event(event) if event.event_type == LISTING_UPDATED => {
                let mut event = event.clone();
                fill_listing(conn, &mut event.data).await?;
                Effect::Event(event)
            }
            Effect::Event(event) if TRIAL_EVENTS.contains(&event.event_type.as_str()) => {
                let mut event = event.clone();
                fill_trial(conn, &mut event.data).await?;
                Effect::Event(event)
            }
            other => other.clone(),
        };
        let copy = for_provider_page(conn, &effect).await?;
        filled.push(effect);
        filled.extend(copy);
    }
    Ok(filled.into_iter().collect())
}

/// The copy of a filled `listing.updated` that the seller's provider page follows (spec 046
/// FR-012), on `provider/{handle}`: one stream may name 32 topics, and a provider lists more
/// sellers than that. `None` for any other event, and for a seller no provider's page lists.
///
/// A seller with no published card is one of those: which workspace it belongs to is not public
/// yet, and the topic is.
async fn for_provider_page(conn: &mut PgConnection, effect: &Effect) -> Result<Option<Effect>> {
    let Effect::Event(event) = effect else {
        return Ok(None);
    };
    let is_workspace_listing =
        event.event_type == LISTING_UPDATED && !event.data["workspace_id"].is_null();
    if !is_workspace_listing {
        return Ok(None);
    }
    let handle = text(&event.data, "seller");
    let Some(page) = ever_now_auth::workspace::provider_of_seller(&mut *conn, &handle).await?
    else {
        return Ok(None);
    };
    let card = ever_now_plugin_profiles::store::profile(&mut *conn, &handle).await?;
    if card.is_none() {
        return Ok(None);
    }
    let mut copy = event.clone();
    copy.topic = format!("provider/{}", page.handle);
    Ok(Some(Effect::Event(copy)))
}

/// Copies a checkout's opaque `ref` into the sale's `time.slot_won.engagement_ref` (spec 033 FR-009);
/// every other effect passes through untouched. Nothing to copy leaves the event's `null`.
#[must_use]
pub fn with_engagement_ref(effects: Effects, engagement_ref: Option<&str>) -> Effects {
    let Some(engagement_ref) = engagement_ref else {
        return effects;
    };
    effects
        .as_slice()
        .iter()
        .map(|effect| match effect {
            Effect::Event(event) if event.event_type == SLOT_WON => {
                let mut event = event.clone();
                event.data["engagement_ref"] = json!(engagement_ref);
                Effect::Event(event)
            }
            other => other.clone(),
        })
        .collect()
}

/// `time.slot_won` version 2's composed fields.
async fn fill_sale(conn: &mut PgConnection, data: &mut Value) -> Result<()> {
    let handle = text(data, "seller");
    let buyer = text(data, "buyer");
    let slot_id = text(data, "slot_id");
    let seller = seller(conn, &handle).await?;

    // The kind every projection states — declared, else what the boards have said (D62) — and
    // `null` for a seller nobody has described, rather than a guess (`seller_kind::reconcile`).
    let kind = crate::seller_kind::effective(conn, &handle)
        .await?
        .map(|kind| kind.kind);
    let team = kind.as_deref() == Some(TEAM);
    // Published members only: a held member is on no public surface, and an endpoint is not the
    // owner's console (spec 030).
    let members = if team {
        ever_now_plugin_profiles::members::published_members(conn, &handle)
            .await?
            .iter()
            .map(|member| {
                json!({
                    "handle": member.handle,
                    "kind": member.kind,
                    "operated": member.operated,
                    "role": member.role,
                })
            })
            .collect()
    } else {
        Vec::new()
    };
    let first_purchase = match seller.workspace_id.as_deref() {
        Some(workspace) => Some(first_from_workspace(conn, workspace, &buyer, &slot_id).await?),
        None => None,
    };

    data["workspace_id"] = json!(seller.workspace_id);
    data["kind"] = json!(kind);
    data["team_id"] = if team { json!(handle) } else { Value::Null };
    data["members"] = Value::Array(members);
    data["managed_by"] = json!(seller.managed_by);
    data["provider_ref"] = json!(seller.provider_ref);
    // 🔒 The link names a deployment and its internal ids. It goes to the seller's own endpoint
    // and nowhere else: `PublicProjection::ever_now_defaults` does not allowlist it, and the coverage
    // test holds that.
    data["ever_ops_link"] = seller.ever_ops_link.unwrap_or(Value::Null);
    data["first_purchase"] = json!(first_purchase);
    if data["engagement_ref"].is_null()
        && let Some(reference) = won_engagement_ref(conn, &slot_id, &buyer, &handle).await?
    {
        data["engagement_ref"] = json!(reference);
    }
    Ok(())
}

/// The engagement `ref` of the checkout whose bid won the round this sale closed (spec 033),
/// or `None`.
///
/// A checkout's `ref` reaches a buy-now through the booking ([`with_engagement_ref`]), which writes
/// the sale in the same transaction. A bid only LEADS at booking: the sale is written by the close,
/// later, from the round — and the round knows the bid's money reference and nothing the request
/// carried beside it. The reference names the request's key, and the checkout row filed under that
/// key, booked by the winner on this seller, holds the `ref`. A bid placed straight on the API has
/// no checkout row and keeps its `null`.
async fn won_engagement_ref(
    conn: &mut PgConnection,
    slot_id: &str,
    buyer: &str,
    seller: &str,
) -> Result<Option<String>> {
    let Some(key) = ever_now_plugin_auction::store::winning_bid_key(conn, slot_id).await? else {
        return Ok(None);
    };
    crate::store::bid_engagement_ref(conn, &key, buyer, seller).await
}

/// `listing.updated`'s composed field (spec 033 FR-015): the seller's workspace, identity's fact.
async fn fill_listing(conn: &mut PgConnection, data: &mut Value) -> Result<()> {
    let workspace_id = ever_now_auth::account_by_handle(conn, &text(data, "seller"))
        .await?
        .and_then(|account| account.workspace_id);
    data["workspace_id"] = json!(workspace_id);
    Ok(())
}

/// The trial events' composed fields: who was asked. The workspace is the one the application is
/// filed under, which the trials plugin already wrote; the rest are the profile's.
async fn fill_trial(conn: &mut PgConnection, data: &mut Value) -> Result<()> {
    let handle = text(data, "seller_handle");
    let seller = seller(conn, &handle).await?;
    let kind = crate::seller_kind::effective(conn, &handle)
        .await?
        .map(|kind| kind.kind);
    data["kind"] = json!(kind);
    data["provider_ref"] = json!(seller.provider_ref);
    data["ever_ops_link"] = seller.ever_ops_link.unwrap_or(Value::Null);
    Ok(())
}

/// `time.slot_started`'s composed fields.
async fn fill_start(conn: &mut PgConnection, data: &mut Value) -> Result<()> {
    let seller = seller(conn, &text(data, "seller")).await?;
    data["workspace_id"] = json!(seller.workspace_id);
    data["managed_by"] = json!(seller.managed_by);
    Ok(())
}

async fn seller(conn: &mut PgConnection, handle: &str) -> Result<Seller> {
    let workspace_id = ever_now_auth::account_by_handle(conn, handle)
        .await?
        .and_then(|account| account.workspace_id);
    let operated = ever_now_plugin_profiles::operated::read(conn, handle)
        .await?
        .unwrap_or_default();
    let provider_ref = operated
        .ever_ops_link
        .as_ref()
        .map(|link| link.provider_ref.clone());
    let ever_ops_link = operated
        .ever_ops_link
        .as_ref()
        .map(serde_json::to_value)
        .transpose()
        .map_err(|error| ever_now_core::EverNowError::internal(error.to_string()))?;
    Ok(Seller {
        workspace_id,
        managed_by: operated.managed_by,
        ever_ops_link,
        provider_ref,
    })
}

/// Whether this sale is the buyer's first from ANY account of the seller's workspace — what a
/// provider running many profiles needs to tell a new client from a returning one. An earlier sale
/// that was refunded or whose capture failed does not count (`store::bought_before`).
///
/// # Two first purchases at once
///
/// Under READ COMMITTED, two sales by one buyer to two accounts of one workspace, committing
/// together, would each read the other's slot as not yet there and both say `true`. The advisory
/// lock below — one key per workspace and buyer, held to the end of the sale's transaction — makes
/// the second wait for the first to commit, and its read (a later statement) then sees the first
/// sale. It serialises only one buyer's purchases from one provider.
///
/// # Where it sits among the sale's other locks
///
/// Not last. Every transaction that takes it takes it at the same point: after the auction has
/// locked its own seller's listing and written the slot, and BEFORE the host applies the effects —
/// which takes the ledger's tail lock — and, on the checkout lane, before the booking stamps the
/// buyer's account row (`mark_activated`). So two transactions that both reach it hold no lock the
/// other will want next except in that same order — their listings are different sellers', and
/// the ledger tail and the buyer's row both come after this lock in each — and the second simply
/// waits at it. A transaction that holds the ledger tail without this lock (any other money
/// movement) never asks for it.
async fn first_from_workspace(
    conn: &mut PgConnection,
    workspace: &str,
    buyer: &str,
    slot_id: &str,
) -> Result<bool> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("first-purchase:{workspace}:{buyer}"))
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    let sellers = ever_now_auth::workspace::account_handles(conn, workspace).await?;
    let earlier =
        ever_now_plugin_auction::store::bought_before(conn, buyer, &sellers, slot_id).await?;
    Ok(!earlier)
}

fn text(data: &Value, key: &str) -> String {
    data.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn upstream(error: impl core::fmt::Display) -> ever_now_core::EverNowError {
    ever_now_core::EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}
