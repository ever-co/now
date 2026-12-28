// SPDX-License-Identifier: Apache-2.0
//! `staging mint-credential`: one workspace credential for a TEST environment, minted by staff.
//!
//! # Why this exists
//!
//! A workspace credential is minted in the console by the workspace's owner, signed in, with their
//! second factor (spec 034 FR-012, D97). That is the only door on production, and this command
//! does not open another one there: it refuses a production database the way `seed-demo` does
//! ([`super::guard`]), before it reads or writes anything.
//!
//! Dev and stage have no owner session, so an integration that needs a credential (Ever Ops
//! registering its webhook and reading sales) cannot be tested at all. This command is that one
//! missing act, for those environments only (spec 034 FR-012a).
//!
//! # What it writes, and what it says about who wrote it
//!
//! The credential row and its audit row, in one transaction, through the same two functions the
//! console's route calls (`workspace::mint_credential`, `workspace::audit`). The audit row is a
//! `credential.mint` like any other, with the same detail keys, and its actor is `staff`
//! ([`ACTOR`]) — never the owner's session, because the owner did not do this.
//!
//! `workspace_credential.created_by` references an account and the command line has none, so it
//! holds the workspace's owner, the account the credential answers to. The audit log is where
//! "who" is recorded, and it says staff.
//!
//! # One live credential per name
//!
//! A second run under the same name is refused: the token is shown once, so a blind re-run would
//! leave two live credentials and nobody able to tell which one is deployed. `--rotate` revokes
//! the live credential(s) of that name and mints the new one in the same transaction, each
//! revocation audited — on an environment with no owner to revoke anything, that is the only way
//! a lost token is ever retired.

use ever_now_auth::workspace::{self, ActorKind, Scope};
use ever_now_db::PgPool;
use sqlx::{Acquire as _, PgConnection};
use time::OffsetDateTime;

use super::guard::{self, Act};
use super::{StagingError, current_database, failed, find_workspace};

/// The audit actor of every row this command writes.
pub const ACTOR: &str = "cli:staging mint-credential";

/// How the production guard names this command.
pub const ACT: Act = Act {
    verb: "mint",
    not_on_production: "A workspace credential on production is minted by the workspace's owner, \
                        signed in, with their second factor (D97). This command is for test \
                        environments, which have no owner session.",
};

/// What the operator asked for.
#[derive(Debug, Clone)]
pub struct Request {
    /// The database the operator believes this is, checked against `current_database()`.
    pub confirm_database: String,
    /// The workspace: its id, as `import-roster` prints it, or a handle it holds.
    pub workspace: String,
    /// The credential's name in the workspace's list.
    pub name: String,
    /// Scope tokens (`webhooks.write`, `events.read`, …).
    pub scopes: Vec<String>,
    /// Revoke the live credential(s) of the same name first.
    pub rotate: bool,
}

/// What was minted. `token` is the raw credential: print it once and drop it.
#[derive(Debug)]
pub struct Minted {
    /// The database it was minted on.
    pub database: String,
    /// The workspace's id.
    pub workspace_id: String,
    /// The workspace's name.
    pub workspace_name: String,
    /// The credential's id.
    pub credential_id: String,
    /// Its name.
    pub name: String,
    /// The first characters of the raw value, as every list shows it.
    pub prefix: String,
    /// Its scopes, in stored order.
    pub scopes: Vec<&'static str>,
    /// The ids `--rotate` revoked.
    pub revoked: Vec<String>,
    /// The raw credential.
    pub token: String,
}

/// The scopes as the console's route parses them, with the route's own sentence for a token that
/// is not one.
fn parse_scopes(tokens: &[String]) -> Result<Vec<Scope>, StagingError> {
    let scopes: Vec<Scope> = tokens
        .iter()
        .map(|token| {
            Scope::parse(token.trim()).ok_or_else(|| {
                StagingError::Invalid(format!(
                    "`{token}` is not a workspace scope; use any of: {}",
                    Scope::ALL.map(Scope::token).join(", ")
                ))
            })
        })
        .collect::<Result<_, _>>()?;
    if scopes.is_empty() {
        return Err(StagingError::Invalid(
            "give the credential at least one scope (--scopes webhooks.write,events.read)"
                .to_owned(),
        ));
    }
    Ok(scopes)
}

/// Mints one credential on the database behind `pool`.
///
/// # Errors
/// As [`mint_on`].
pub async fn mint(pool: &PgPool, request: &Request) -> Result<Minted, StagingError> {
    let mut conn = pool.acquire().await.map_err(failed)?;
    let database = current_database(&mut conn).await?;
    mint_on(&mut conn, &database, request, OffsetDateTime::now_utc()).await
}

/// [`mint`] with the database's name and the clock supplied, so a test can state "this connection
/// is to `ever_now_prod`" and assert that nothing was written.
///
/// The guard runs first, on `database` alone: a refusal reads no workspace and writes no row.
///
/// # Errors
/// [`StagingError::Refused`] from the production guard; [`StagingError::Invalid`] for a request
/// that cannot be honoured (an unknown scope, an unknown or suspended workspace, a name already
/// live) — nothing was written; [`StagingError::Failed`] when the database fails, and then the
/// transaction did not commit.
pub async fn mint_on(
    conn: &mut PgConnection,
    database: &str,
    request: &Request,
    now: OffsetDateTime,
) -> Result<Minted, StagingError> {
    guard::check(database, &request.confirm_database, &ACT).map_err(StagingError::Refused)?;
    let scopes = parse_scopes(&request.scopes)?;
    let name = request.name.trim();

    let mut tx = conn.begin().await.map_err(failed)?;
    let found = find_workspace(&mut tx, database, &request.workspace).await?;

    let live: Vec<workspace::CredentialSummary> = workspace::list_credentials(&mut tx, &found.id)
        .await
        .map_err(failed)?
        .into_iter()
        .filter(|credential| credential.revoked_at.is_none() && credential.name == name)
        .collect();
    if !live.is_empty() && !request.rotate {
        return Err(StagingError::Invalid(format!(
            "workspace `{}` already has a live credential named `{name}` ({}). Its token was \
             shown once and cannot be read back. Pass --rotate to revoke it and mint a new one, \
             or choose another --name.",
            found.id,
            live.iter()
                .map(|credential| format!("{}…", credential.prefix))
                .collect::<Vec<_>>()
                .join(", ")
        )));
    }
    let mut revoked = Vec::with_capacity(live.len());
    for credential in &live {
        workspace::revoke_credential(&mut tx, &found.id, &credential.id, now)
            .await
            .map_err(failed)?;
        workspace::audit(
            &mut tx,
            &found.id,
            ActorKind::Staff,
            ACTOR,
            "credential.revoke",
            Some(&credential.id),
            &serde_json::json!({ "replaced_by": "rotate" }),
            now,
        )
        .await
        .map_err(failed)?;
        revoked.push(credential.id.clone());
    }

    let issued = workspace::mint_credential(
        &mut tx,
        &found.id,
        name,
        &scopes,
        &found.owner_account_id,
        now,
    )
    .await
    .map_err(|error| StagingError::Invalid(error.to_string()))?;
    let tokens: Vec<&'static str> = issued
        .summary
        .scopes
        .iter()
        .map(|scope| scope.token())
        .collect();
    // The same action and the same detail keys as the console's mint, so a reader of the audit
    // log parses one shape. The actor is what differs, and it is the truth: staff, by this command.
    workspace::audit(
        &mut tx,
        &found.id,
        ActorKind::Staff,
        ACTOR,
        "credential.mint",
        Some(&issued.summary.id),
        &serde_json::json!({
            "name": issued.summary.name,
            "prefix": issued.summary.prefix,
            "scopes": tokens,
        }),
        now,
    )
    .await
    .map_err(failed)?;
    tx.commit().await.map_err(failed)?;

    Ok(Minted {
        database: database.to_owned(),
        workspace_id: found.id,
        workspace_name: found.name,
        credential_id: issued.summary.id,
        name: issued.summary.name,
        prefix: issued.summary.prefix,
        scopes: tokens,
        revoked,
        token: issued.raw,
    })
}

impl Minted {
    /// What the operator reads: everything but the token. Printed to stderr, so capturing the
    /// command's output captures the token alone.
    #[must_use]
    pub fn describe(&self) -> String {
        let mut lines = vec![
            format!("database: {}", self.database),
            format!("workspace: {} ({})", self.workspace_id, self.workspace_name),
            format!(
                "credential: {} `{}` {}…",
                self.credential_id, self.name, self.prefix
            ),
            format!("scopes: {}", self.scopes.join(", ")),
        ];
        if !self.revoked.is_empty() {
            lines.push(format!("revoked: {}", self.revoked.join(", ")));
        }
        lines.push(
            "the token is the one line on stdout. It is shown once and stored nowhere: put it in \
             the secret store now."
                .to_owned(),
        );
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::super::{StagingError, guard};
    use super::{ACT, parse_scopes};

    /// The same guard as `seed-demo`, and the same two sentences with this command's verb.
    #[test]
    fn it_refuses_production_in_the_seed_commands_words() {
        assert!(guard::check("ever_now_dev", "ever_now_dev", &ACT).is_ok());
        assert!(guard::check("ever_now_stage", "ever_now_stage", &ACT).is_ok());
        let mismatch = guard::check("ever_now_prod", "ever_now_stage", &ACT)
            .expect_err("the wrong connection");
        assert_eq!(
            mismatch.to_string(),
            "refusing to mint: you confirmed database `ever_now_stage`, but this connection is to \
             `ever_now_prod`. Check DATABASE_URL and any port-forward before rerunning."
        );
        let production = guard::check("ever_now_prod", "ever_now_prod", &ACT)
            .expect_err("production, named correctly, is still refused");
        assert!(
            production
                .to_string()
                .starts_with("refusing to mint: `ever_now_prod` names a production database. "),
            "{production}"
        );
        assert!(production.to_string().contains("second factor (D97)"));
    }

    #[test]
    fn an_unknown_scope_is_named_with_the_scopes_that_exist() {
        let wanted = ["webhooks.write", "events.read", "payouts.read"].map(str::to_owned);
        assert_eq!(parse_scopes(&wanted).expect("three real scopes").len(), 3);
        let Err(StagingError::Invalid(message)) = parse_scopes(&["sales.read".to_owned()]) else {
            panic!("an unknown scope was accepted");
        };
        assert!(message.contains("`sales.read` is not a workspace scope"));
        assert!(message.contains("events.read"), "{message}");
        assert!(matches!(parse_scopes(&[]), Err(StagingError::Invalid(_))));
    }
}
