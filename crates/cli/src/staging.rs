// SPDX-License-Identifier: Apache-2.0
//! `ever-now-admin staging …` — staff acts for TEST environments (spec 034 FR-012a, spec 045).
//!
//! The acts themselves are `ever_now_api::staging`; this is what the binary adds around the
//! take-over: the process's own composition, read from the environment the API in the same pod
//! reads, so the payee is onboarded on the rail the API moves money with and its route is written
//! to the store the API reads it from.
//!
//! # Run it where the API runs
//!
//! ```text
//! kubectl exec -n <namespace> deploy/ever-now-api -- \
//!   ever-now-admin staging take-over --confirm-database ever_now_dev --workspace northwind-studio --dry-run
//! ```
//!
//! Both commands refuse a production database before they read or write anything else
//! (`ever_now_api::staging::guard`), and apply no migration.

use ever_now_api::AppState;
use ever_now_api::staging::take_over::{self, ACT, Request, TakeOver};
use ever_now_api::staging::{StagingError, current_database, guard};
use ever_now_db::PgPool;

/// The state a take-over runs against: the database, the money scope and the payment rail this
/// environment names. No moderation screen and no object store: a take-over screens nothing and
/// stores no picture.
///
/// # Errors
/// A money scope or a rail this environment states wrongly.
pub fn compose(pool: PgPool) -> Result<AppState, String> {
    let scope = ever_now_plugin_host::MoneyScope::from_env().map_err(|error| error.to_string())?;
    let state = AppState::new(ever_now_realtime::Hub::new())
        .with_pool(pool)
        .with_money_scope(scope);
    crate::import_roster::attach_rail(state)
}

/// Runs `staging take-over` against the database at `database_url`, with this process's
/// environment.
///
/// The guard runs here too, before the rail is composed: a refused run builds no payment client.
/// [`take_over::take_over`] runs it again, because that function must be safe to call on its own.
///
/// # Errors
/// As [`take_over::take_over`]; a composition that fails is [`StagingError::Invalid`], because
/// nothing was written.
pub async fn run_take_over(
    database_url: &str,
    request: &Request,
) -> Result<TakeOver, StagingError> {
    let failed = |error: String| StagingError::Failed(error);
    let pool = ever_now_db::connect(database_url, 2)
        .await
        .map_err(|error| failed(error.to_string()))?;
    {
        let mut conn = pool
            .acquire()
            .await
            .map_err(|error| failed(error.to_string()))?;
        let database = current_database(&mut conn).await?;
        guard::check(&database, &request.confirm_database, &ACT).map_err(StagingError::Refused)?;
        guard::live_key(std::env::vars(), &ACT).map_err(StagingError::Refused)?;
    }
    let state = compose(pool).map_err(StagingError::Invalid)?;
    take_over::take_over(&state, request, std::env::vars()).await
}
