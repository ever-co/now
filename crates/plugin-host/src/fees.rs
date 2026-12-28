// SPDX-License-Identifier: Apache-2.0
//! D115's fees, as the host reads and applies them.
//!
//! Two things live here because they are the host's and not a plugin's:
//!
//! * **The schedule** ([`load_fee_schedule`]): the `fee_schedule` rows, read once at boot into the
//!   [`crate::MoneyScope`] every money command is applied under. A plugin never chooses a rate.
//! * **The seller's month** ([`seller_month_volume`]): the counted gross a seller has settled this
//!   calendar month, which prices the seller fee at each settlement (FR-005, FR-007, FR-008).
//!   Counted means FR-041's partition: a sale to the seller's own linked account does not move
//!   them toward Pro, for the fee and the badge alike. The linkage itself is the payment rail's
//!   knowledge, so it reaches the host through [`SellerLinkage`], supplied by the composition root.

use std::collections::HashSet;

use ever_now_core::{EverNowError, FeeBand, FeeSchedule, Result};
use sqlx::{PgConnection, Row};

/// FR-041's question, asked by settlement: which of these buyers are the seller's own accounts?
///
/// A port rather than a dependency: the answer lives in the payment rail's records (the
/// instrument identities it saw), the rail belongs to the checkout composition, and the host sits
/// below both. The composition root adapts its rail to this.
#[async_trait::async_trait]
pub trait SellerLinkage: Send + Sync {
    /// The subset of `buyers` linked to `seller` (a handle).
    ///
    /// # Errors
    /// Storage failure. Not "nobody is linked": an error read as an empty set would price a
    /// self-dealer's own purchases toward Pro whenever the database hiccups.
    async fn linked_buyers(
        &self,
        conn: &mut PgConnection,
        seller: &str,
        buyers: &[String],
    ) -> Result<HashSet<String>>;
}

/// The fee schedule in force: the latest `fee_schedule` row per side whose `effective_from` has
/// passed, in USD (the only currency the product prices in today).
///
/// A side with no row falls back to D115's figures, which equal the rows the migration seeds, so a
/// database migrated by this build always reads the same schedule the code defaults to.
///
/// # Errors
/// [`EverNowError::Upstream`] when the table cannot be read. A boot that cannot read its fees must not
/// guess them.
pub async fn load_fee_schedule(conn: &mut PgConnection) -> Result<FeeSchedule> {
    let rows = sqlx::query(
        "SELECT DISTINCT ON (side) side, threshold_minor, starter_bps, pro_bps
           FROM fee_schedule
          WHERE currency = 'USD' AND effective_from <= now()
          ORDER BY side, effective_from DESC",
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| upstream(&e))?;
    let mut schedule = FeeSchedule::D115;
    for row in rows {
        let side: String = row.try_get("side").map_err(|e| upstream(&e))?;
        let band = FeeBand {
            threshold_minor: row.try_get("threshold_minor").map_err(|e| upstream(&e))?,
            starter_bps: row.try_get("starter_bps").map_err(|e| upstream(&e))?,
            pro_bps: row.try_get("pro_bps").map_err(|e| upstream(&e))?,
        };
        match side.as_str() {
            "buyer" => schedule.buyer = band,
            "seller" => schedule.seller = band,
            _ => {}
        }
    }
    Ok(schedule)
}

/// The counted gross `seller` (a handle) has settled since `since`, minor units.
///
/// Every settled sale at its price, reversals netted out, less the sales whose buyer `linkage`
/// names as the seller's own. With no linkage (a deployment whose rail records no instrument
/// identity) nothing can be excluded and every sale counts, as the boards count it there.
///
/// # Errors
/// Storage failure, from the ledger or the linkage port.
pub async fn seller_month_volume(
    conn: &mut PgConnection,
    linkage: Option<&dyn SellerLinkage>,
    seller: &str,
    since: time::OffsetDateTime,
) -> Result<i64> {
    let rows: Vec<(Option<String>, i64)> =
        ever_now_ledger::settled_gross_by_payer(conn, &[format!("seller:{seller}")], since, None)
            .await?
            .into_iter()
            .map(|(_, buyer, gross)| (buyer, gross))
            .collect();
    let linked = match linkage {
        Some(linkage) => {
            let buyers: Vec<String> = rows.iter().filter_map(|(buyer, _)| buyer.clone()).collect();
            if buyers.is_empty() {
                HashSet::new()
            } else {
                linkage.linked_buyers(conn, seller, &buyers).await?
            }
        }
        None => HashSet::new(),
    };
    Ok(rows
        .iter()
        .filter(|(buyer, _)| buyer.as_ref().is_none_or(|buyer| !linked.contains(buyer)))
        .map(|(_, gross)| *gross)
        .sum())
}

fn upstream(error: &sqlx::Error) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}
