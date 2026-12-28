// SPDX-License-Identifier: Apache-2.0
//! Staff acts for TEST environments only: `ever-now-admin staging …` (spec 034 FR-012a, spec 045).
//!
//! # Why these exist
//!
//! Two things on Ever Now belong to a workspace's owner and to nobody else: minting a workspace
//! credential (signed in, with the second factor — D97), and taking a provisioned workspace over
//! (accepting the seller terms and onboarding the payee its sales are paid to — spec 045). On
//! production they stay the owner's, and nothing in this module changes that.
//!
//! Dev and stage have no owner. A workspace there is provisioned by the roster import for an owner
//! who never signs in, so nobody can pass either gate: an integration that needs a credential
//! cannot be tested, and since the import puts a listing on sale only for an owner who accepted the
//! terms and an account routed to a payee, nothing on those environments can be bought at all.
//! These two commands are the missing acts, for those environments:
//!
//! - [`credential::mint`] — one workspace credential;
//! - [`take_over::take_over`] — the owner's take-over: the terms, the workspace's own payee on the
//!   deployment's rail, a route for every account, and the listings on sale.
//!
//! # Refusing production
//!
//! Every command here calls [`guard::check`] before it reads or writes anything else. It is the
//! guard `seed-demo` uses, kept in one place so the two cannot drift: the operator names the
//! database, the name must be the connection's own, and a name that reads as production is refused
//! also when it was confirmed correctly. The take-over, which touches the payment rail, also
//! refuses a process that holds a live payment key ([`guard::live_key`]).
//!
//! # Audited as what they are
//!
//! Every row these commands write is on the workspace's audit log with the route's own action and
//! detail keys, and `staff` as its actor, with the command's name. Never the owner's session: the
//! owner did not do this, and the log a provider reads must not say they did.

pub mod credential;
pub mod guard;
pub mod take_over;

/// Why a staging command wrote nothing, or stopped.
#[derive(Debug)]
pub enum StagingError {
    /// The production guard refused. Nothing was read or written.
    Refused(guard::Refused),
    /// The request cannot be honoured as asked. Nothing was written to the database by the step
    /// that says so. A payment rail that refused may have kept something of its own first, and
    /// then the message names it.
    Invalid(String),
    /// The database or the rail failed, or the rail gave no answer that could be read.
    Failed(String),
}

impl core::fmt::Display for StagingError {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Refused(refused) => refused.fmt(formatter),
            Self::Invalid(message) | Self::Failed(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for StagingError {}

impl StagingError {
    /// Whether nothing at all was written to the database: a refusal by the guard or by the
    /// request's own shape. It says nothing about a payment rail, which is not ours to roll back.
    #[must_use]
    pub const fn wrote_nothing(&self) -> bool {
        matches!(self, Self::Refused(_) | Self::Invalid(_))
    }
}

pub(crate) fn failed<E: core::fmt::Display>(error: E) -> StagingError {
    StagingError::Failed(error.to_string())
}

/// The connection's own database name: what [`guard::check`] compares the operator's with.
///
/// # Errors
/// [`StagingError::Failed`] when the database cannot be asked.
pub async fn current_database(conn: &mut sqlx::PgConnection) -> Result<String, StagingError> {
    sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&mut *conn)
        .await
        .map_err(failed)
}

/// The workspace a staging command names: by its id, or by a handle it holds — a seller's or its
/// page's. The second form is what an operator has at hand (`northwind-studio`), the first is what
/// `import-roster` prints.
///
/// # Errors
/// [`StagingError::Invalid`] when there is none, or it is suspended; [`StagingError::Failed`] on
/// storage failure.
pub(crate) async fn find_workspace(
    conn: &mut sqlx::PgConnection,
    database: &str,
    named: &str,
) -> Result<ever_now_auth::workspace::Workspace, StagingError> {
    use ever_now_auth::workspace;
    let named = named.trim();
    let mut found = workspace::workspace_by_id(conn, named)
        .await
        .map_err(failed)?;
    if found.is_none() {
        let handle = named.trim_start_matches('@').to_lowercase();
        let holder = ever_now_auth::account_by_handle(conn, &handle)
            .await
            .map_err(failed)?
            .and_then(|account| account.workspace_id);
        if let Some(id) = holder {
            found = workspace::workspace_by_id(conn, &id)
                .await
                .map_err(failed)?;
        }
    }
    let Some(found) = found else {
        return Err(StagingError::Invalid(format!(
            "no workspace `{named}` on `{database}`: give the id `import-roster` prints, or a \
             handle the workspace holds (a seller's, or its page's)"
        )));
    };
    if found.suspended_at.is_some() {
        return Err(StagingError::Invalid(format!(
            "workspace `{}` is suspended; nothing is done for a suspended workspace",
            found.id
        )));
    }
    Ok(found)
}
