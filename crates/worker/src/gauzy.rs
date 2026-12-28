// SPDX-License-Identifier: Apache-2.0
//! The Gauzy connector's loop (spec 041): committed sales become time logs in each seller's Gauzy.
//!
//! # Why the worker composes it
//!
//! The connector plugin may not read `p_auction` (constitution I), and it may not depend on the
//! auction plugin either (no sibling edges). The worker is the composition root that may see both,
//! so [`AuctionSlots`] is here: the plugin asks for a slot through `SlotLookup`, and this answers
//! through the auction plugin's own store functions.
//!
//! # Its own task, its own pace
//!
//! The loop runs beside the money loop rather than inside it, for the reason the mail loop does: a
//! Gauzy that answers slowly must never hold up a job, a refund or a notification. It is only
//! spawned when `EVER_NOW_GAUZY=1`, and it returns at once without `EVER_NOW_GAUZY_SECRET_KEY` — a
//! credential it cannot open is a credential it cannot use (FR-002).

use std::time::Duration;

use ever_now_core::Result;
use ever_now_plugin_auction::store::{self as auction, SoldBlock};
use ever_now_plugin_gauzy::Settings;
use ever_now_plugin_gauzy::intake::{SlotLookup, hold_pass, intake_pass};
use ever_now_plugin_gauzy::record::SlotFacts;
use ever_now_plugin_gauzy::writer::{Context, write_pass};
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use tracing::{info, warn};

/// The slowest the loop ever ticks when idle. A record waits at least a refusal window (two hours
/// or more) before it is written, so a few seconds of latency is nothing a seller can see.
pub const IDLE: Duration = Duration::from_secs(5);

/// Slots, read through the auction plugin's store.
#[derive(Debug, Clone, Copy, Default)]
pub struct AuctionSlots;

fn facts(block: SoldBlock) -> SlotFacts {
    SlotFacts {
        slot_id: block.id,
        seller: block.seller,
        start: block.start_at,
        end: block.end_at,
        release_state: block.release_state,
        // Pool sales arrive with Feature 039: until it lands there is no pool, and every
        // sale's minutes are its slot's.
        pool: false,
    }
}

#[async_trait::async_trait]
impl SlotLookup for AuctionSlots {
    async fn by_id(&self, conn: &mut PgConnection, slot_id: &str) -> Result<Option<SlotFacts>> {
        Ok(auction::sold_block(conn, slot_id).await?.map(facts))
    }

    async fn by_sale(&self, conn: &mut PgConnection, sale: &str) -> Result<Option<SlotFacts>> {
        Ok(auction::sold_block_by_capture(conn, sale).await?.map(facts))
    }
}

/// One tick: intake, holds, writes. Returns whether it found nothing to do.
pub async fn gauzy_once(pool: &PgPool, context: &Context, now: OffsetDateTime) -> bool {
    let mut conn = match pool.acquire().await {
        Ok(conn) => conn,
        Err(error) => {
            warn!(%error, "gauzy pass could not acquire a connection; retrying next loop");
            return true;
        }
    };
    let intake_idle = match intake_pass(&mut conn, &AuctionSlots, 200).await {
        Ok(report) => report.is_idle(),
        Err(error) => {
            warn!(%error, "gauzy intake failed; retrying next loop");
            true
        }
    };
    if let Err(error) = hold_pass(&mut conn, &AuctionSlots, now, None, 200).await {
        warn!(%error, "gauzy hold pass failed; retrying next loop");
    }
    drop(conn);
    match write_pass(pool, context, now, None).await {
        Ok(report) => {
            if !report.is_idle() {
                info!(
                    created = report.created,
                    updated = report.updated,
                    deleted = report.deleted,
                    parked = report.parked,
                    needs_mapping = report.needs_mapping,
                    retried = report.retried,
                    needs_credentials = report.needs_credentials,
                    "gauzy write pass"
                );
            }
            intake_idle && report.is_idle()
        }
        Err(error) => {
            warn!(%error, "gauzy write pass failed; retrying next loop");
            true
        }
    }
}

/// The rail id of the in-memory fake (`ever-now-plugin-payments-fake`).
pub const FAKE_RAIL: &str = "fake";

/// Refuses the loopback door (`EVER_NOW_GAUZY_ALLOW_LOOPBACK=1`) on a production posture.
///
/// The worker binds nothing, so its posture is the money rail's: only a worker composed on the
/// in-memory FAKE rail is a development deployment. `rail` is the rail the composition root
/// actually built — never `EVER_NOW_DEMO_MODE`, which `compose::build` ignores for a compiled provider:
/// `EVER_NOW_RAIL=stripe EVER_NOW_DEMO_MODE=1` is a live-money worker, and `docker-compose.yml` defaults the
/// demo flag on (the mistake `compose.rs` guards against for the direct money lanes).
/// Anywhere but the fake, a seller could point their feed at a loopback port of the worker's pod.
///
/// # Errors
/// The refusal, naming the flag and the rail.
pub fn check_loopback_posture(loopback: bool, rail: &str) -> Result<(), String> {
    if loopback && rail != FAKE_RAIL {
        return Err(format!(
            "EVER_NOW_GAUZY_ALLOW_LOOPBACK=1 lets the Gauzy connector call this machine's loopback, \
             which only a development stack on the fake rail may do — this worker is on the \
             `{rail}` rail, so it refuses to start. Unset the flag."
        ));
    }
    Ok(())
}

/// Runs until cancelled. Dormant — returns at once — without a sealing key.
pub async fn run(
    pool: PgPool,
    settings: Settings,
    idle_delay: Duration,
    cancel: tokio_util::sync::CancellationToken,
) {
    let Some(keys) = settings.keys else {
        info!(
            "EVER_NOW_GAUZY=1 without EVER_NOW_GAUZY_SECRET_KEY: the Gauzy connector is dormant and \
             writes nothing"
        );
        return;
    };
    // One context for the life of the loop: it keeps the access tokens between passes.
    let context = Context::new(keys, settings.transport);
    info!("Gauzy connector running");
    let idle = idle_delay.max(IDLE);
    loop {
        if cancel.is_cancelled() {
            return;
        }
        let idle_now = tokio::select! {
            idle_now = gauzy_once(&pool, &context, OffsetDateTime::now_utc()) => idle_now,
            () = cancel.cancelled() => return,
        };
        if idle_now {
            tokio::select! {
                () = tokio::time::sleep(idle) => {},
                () = cancel.cancelled() => return,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::check_loopback_posture;

    #[test]
    fn the_loopback_door_is_refused_outside_the_demo_stack() {
        // A live-money rail is refused whatever `EVER_NOW_DEMO_MODE` says — the flag is not an input
        // (`EVER_NOW_RAIL=stripe EVER_NOW_DEMO_MODE=1` would otherwise boot with the door open).
        assert!(check_loopback_posture(true, "stripe").is_err());
        // The controls: the fake rail may open it, and a closed door needs no posture.
        assert!(check_loopback_posture(true, super::FAKE_RAIL).is_ok());
        assert!(check_loopback_posture(false, "stripe").is_ok());
    }
}
