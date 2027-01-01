// SPDX-License-Identifier: Apache-2.0
//! Seller workspaces: a provider's people, the seller accounts it owns, and the credential its
//! Ever Ops instance acts under (spec 034, ruling D120).
//!
//! # What a workspace is, and what it is not
//!
//! A provider lists dozens of profiles and must keep **1 account = 1 handle** (D120 §1). So the
//! workspace does not merge accounts: it OWNS them. A workspace-owned account is an ordinary seller
//! — one handle, a profile, a listing, sales — with **no mailbox and no login**. The workspace's
//! people (owner, admins, members) sign in with their own accounts and act for it.
//!
//! # The credential, and why it is a different table from `api_key`
//!
//! An operator key (`ever_now_live_…`, [`crate::keys`]) acts as ONE account on the BUY side, inside two
//! caps the operator typed (D96 §2). A workspace credential (`ever_now_ws_…`) acts for a WORKSPACE on the
//! SELL side only, and has no buy-side authority at all — which is why it carries no caps (D120 §3).
//! Two prefixes, two tables: a lookup in one can never resolve a credential of the other kind, and the
//! API's credential classification ([`looks_like_credential`]) needs no database round trip.
//!
//! What a credential may do is a CLOSED vocabulary ([`Scope`]), checked in code and in the column's
//! CHECK — the same discipline [`crate::scopes`] uses for staff capabilities. What it may NEVER do —
//! mint, widen or rotate credentials, attach payees, change membership, retire a handle — is not a
//! scope at all: those routes take a signed-in owner and the owner's second factor.

use sqlx::{PgConnection, Row as _};
use time::{Duration, OffsetDateTime};
use ulid::Ulid;

use crate::{Account, mint_token, token_hash, upstream};
use ever_now_core::{EverNowError, Result};

/// The prefix every raw workspace credential carries — recognisable in a log or a secret scan, and
/// the discriminator the API reads before any lookup.
pub const CREDENTIAL_PREFIX: &str = "ever_now_ws_";

/// How much of a raw credential the console may show: enough to tell two apart, far too little to
/// reconstruct the rest.
pub const CREDENTIAL_PREFIX_DISPLAY: usize = CREDENTIAL_PREFIX.len() + 6;

/// At most this many accounts per workspace (OP-034-8).
pub const MAX_ACCOUNTS: i64 = 1_000;

/// Account creations per workspace per minute (OP-034-8).
pub const ACCOUNT_CREATIONS_PER_MINUTE: i64 = 60;

/// Other writes per workspace per minute (FR-021).
pub const WRITES_PER_MINUTE: i64 = 600;

/// `last_used_at` is written at most this often per credential (FR-015). Every request reads the
/// credential; writing the row on every one would turn a read path into a hot row.
pub const LAST_USED_RESOLUTION: Duration = Duration::minutes(1);

/// The audit action every account creation is recorded under; the creation rate is counted on it.
pub const ACTION_ACCOUNT_CREATE: &str = "account.create";

/// The audit action a credential's (coalesced) use is recorded under. Not a write: the write rate
/// does not count it.
pub const ACTION_CREDENTIAL_USE: &str = "credential.use";

/// Whether a raw bearer value is a workspace credential.
#[must_use]
pub fn looks_like_credential(raw: &str) -> bool {
    raw.starts_with(CREDENTIAL_PREFIX)
}

/// What a workspace credential may do (FR-011). Closed: an unknown scope can be neither named here
/// nor stored (the column CHECK lists the same nine).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Scope {
    /// Create accounts; pause and deactivate them.
    AccountsWrite,
    /// Write profiles and listings.
    ListingWrite,
    /// Push operator windows.
    AvailabilityWrite,
    /// Register and disable workspace webhook endpoints.
    WebhooksWrite,
    /// Read the workspace's event replay (`GET /v1/seller-workspace/events`, spec 033): every
    /// event its endpoints are posted, including each operated profile's Ever Ops link and every
    /// sale's price — which is why reading the sales read-back (`payouts.read`) does not grant it.
    EventsRead,
    /// Choose each account's payee among the payees the owner attached.
    PayoutsRoute,
    /// Read the sales and payouts read-back.
    PayoutsRead,
    /// Post usage reports (spec 039's routes).
    UsageWrite,
    /// Decide trial applications (spec 040's routes).
    TrialDecide,
}

impl Scope {
    /// Every scope, in the order the console lists them.
    pub const ALL: [Self; 9] = [
        Self::AccountsWrite,
        Self::ListingWrite,
        Self::AvailabilityWrite,
        Self::WebhooksWrite,
        Self::EventsRead,
        Self::PayoutsRoute,
        Self::PayoutsRead,
        Self::UsageWrite,
        Self::TrialDecide,
    ];

    /// The stored and wire form.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::AccountsWrite => "accounts.write",
            Self::ListingWrite => "listing.write",
            Self::AvailabilityWrite => "availability.write",
            Self::WebhooksWrite => "webhooks.write",
            Self::EventsRead => "events.read",
            Self::PayoutsRoute => "payouts.route",
            Self::PayoutsRead => "payouts.read",
            Self::UsageWrite => "usage.write",
            Self::TrialDecide => "trial.decide",
        }
    }

    /// Parses the wire form; `None` for anything outside the vocabulary.
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|scope| scope.token() == token)
    }
}

/// A person's role in a workspace (FR-004).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Everything, including credentials, payees, members and handle retirement.
    Owner,
    /// Accounts, profiles, listings, availability, webhooks, payout routing, trials, relay, reads.
    Admin,
    /// Reads only.
    Member,
}

impl Role {
    /// The stored form.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Admin => "admin",
            Self::Member => "member",
        }
    }

    /// Parses the stored form.
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "owner" => Some(Self::Owner),
            "admin" => Some(Self::Admin),
            "member" => Some(Self::Member),
            _ => None,
        }
    }

    /// Whether the role may write what a credential may write.
    #[must_use]
    pub const fn can_write(self) -> bool {
        matches!(self, Self::Owner | Self::Admin)
    }
}

/// A workspace row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    /// ULID.
    pub id: String,
    /// The provider's name for it.
    pub name: String,
    /// The owner's own (personal) account.
    pub owner_account_id: String,
    /// The merchant of record it contracts with (D66).
    pub platform_entity: String,
    /// The seller-terms version the owner accepted, or `None` for a workspace staff provisioned
    /// whose owner has not accepted yet (spec 045).
    pub tos_version: Option<String>,
    /// When they accepted; `None` exactly when [`Self::tos_version`] is.
    pub tos_accepted_at: Option<OffsetDateTime>,
    /// When it was created.
    pub created_at: OffsetDateTime,
    /// When staff suspended it (FR-051), if they did.
    pub suspended_at: Option<OffsetDateTime>,
    /// Why, as staff recorded it.
    pub suspended_reason: Option<String>,
}

/// The workspace columns every reader selects — a macro, so each query stays one static string.
macro_rules! workspace_columns {
    () => {
        "w.id, w.name, w.owner_account_id, w.platform_entity, w.tos_version, w.tos_accepted_at, \
         w.created_at, w.suspended_at, w.suspended_reason"
    };
}

fn read_workspace(row: &sqlx::postgres::PgRow) -> Result<Workspace> {
    Ok(Workspace {
        id: row.try_get("id").map_err(upstream)?,
        name: row.try_get("name").map_err(upstream)?,
        owner_account_id: row.try_get("owner_account_id").map_err(upstream)?,
        platform_entity: row.try_get("platform_entity").map_err(upstream)?,
        tos_version: row.try_get("tos_version").map_err(upstream)?,
        tos_accepted_at: row.try_get("tos_accepted_at").map_err(upstream)?,
        created_at: row.try_get("created_at").map_err(upstream)?,
        suspended_at: row.try_get("suspended_at").map_err(upstream)?,
        suspended_reason: row.try_get("suspended_reason").map_err(upstream)?,
    })
}

/// Creates a workspace with `owner` as its owner (FR-001, FR-002).
///
/// The owner must be a PERSON: an account with a mailbox, not itself workspace-owned. Creating one
/// records the owner's acceptance of the current seller terms for every account the workspace will
/// hold (Ever Now's seller terms apply to the workspace owner).
///
/// # Errors
/// [`EverNowError::Invalid`] for a bad name or an owner without a mailbox; [`EverNowError::Upstream`] on
/// storage failure.
pub async fn create_workspace(
    tx: &mut PgConnection,
    owner: &Account,
    name: &str,
    platform_entity: &str,
    tos_version: &str,
    now: OffsetDateTime,
) -> Result<Workspace> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 80 {
        return Err(EverNowError::invalid(
            "give the workspace a name of 1–80 characters",
        ));
    }
    if owner.email.is_none() || owner.workspace_id.is_some() {
        return Err(EverNowError::invalid(
            "a workspace is opened by a person signed in with their own e-mail, not by a seller account a workspace owns",
        ));
    }
    let id = Ulid::new().to_string();
    sqlx::query(
        "INSERT INTO workspace (id, name, owner_account_id, platform_entity, tos_version,
                                tos_accepted_at, created_at)
         VALUES ($1, $2, $3, $4, $5, $6, $6)",
    )
    .bind(&id)
    .bind(name)
    .bind(&owner.id)
    .bind(platform_entity)
    .bind(tos_version)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    sqlx::query(
        "INSERT INTO workspace_member (workspace_id, account_id, role, added_by, added_at, accepted_at)
         VALUES ($1, $2, 'owner', $2, $3, $3)",
    )
    .bind(&id)
    .bind(&owner.id)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    Ok(Workspace {
        id,
        name: name.to_owned(),
        owner_account_id: owner.id.clone(),
        platform_entity: platform_entity.to_owned(),
        tos_version: Some(tos_version.to_owned()),
        tos_accepted_at: Some(now),
        created_at: now,
        suspended_at: None,
        suspended_reason: None,
    })
}

/// Provisions a workspace FOR `owner`, by staff, before the owner has acted (spec 045).
///
/// Two things differ from [`create_workspace`], and both are the point. No acceptance of the seller
/// terms is recorded, because the owner has not accepted anything: the two columns stay `NULL`
/// until [`record_seller_terms`]. And the owner's membership is PENDING (`accepted_at` `NULL`), the
/// state an invited person is in (FR-003): until the owner signs in with their own mailbox and
/// accepts, they read nothing, change nothing and receive no seller mail — an address typed wrong
/// by an operator must not hand a stranger a workspace.
///
/// # Errors
/// [`EverNowError::Invalid`] for a bad name or an owner without a mailbox; [`EverNowError::Upstream`]
/// on storage failure.
pub async fn provision_workspace(
    tx: &mut PgConnection,
    owner: &Account,
    name: &str,
    platform_entity: &str,
    now: OffsetDateTime,
) -> Result<Workspace> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 80 {
        return Err(EverNowError::invalid(
            "give the workspace a name of 1–80 characters",
        ));
    }
    if owner.email.is_none() || owner.workspace_id.is_some() {
        return Err(EverNowError::invalid(
            "a workspace is owned by a person with their own e-mail, not by a seller account a workspace owns",
        ));
    }
    let id = Ulid::new().to_string();
    sqlx::query(
        "INSERT INTO workspace (id, name, owner_account_id, platform_entity, created_at)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(&id)
    .bind(name)
    .bind(&owner.id)
    .bind(platform_entity)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    sqlx::query(
        "INSERT INTO workspace_member (workspace_id, account_id, role, added_by, added_at)
         VALUES ($1, $2, 'owner', $2, $3)",
    )
    .bind(&id)
    .bind(&owner.id)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    Ok(Workspace {
        id,
        name: name.to_owned(),
        owner_account_id: owner.id.clone(),
        platform_entity: platform_entity.to_owned(),
        tos_version: None,
        tos_accepted_at: None,
        created_at: now,
        suspended_at: None,
        suspended_reason: None,
    })
}

/// The workspace `owner_account_id` owns under exactly `name`, oldest first — how a re-run of the
/// roster import finds the workspace its first run provisioned (spec 045), and how it finds one the
/// owner opened themselves under the same name.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn workspace_of_owner_named(
    conn: &mut PgConnection,
    owner_account_id: &str,
    name: &str,
) -> Result<Option<Workspace>> {
    let row = sqlx::query(concat!(
        "SELECT ",
        workspace_columns!(),
        " FROM workspace w WHERE w.owner_account_id = $1 AND w.name = $2
          ORDER BY w.created_at, w.id LIMIT 1"
    ))
    .bind(owner_account_id)
    .bind(name.trim())
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.map(|row| read_workspace(&row)).transpose()
}

/// Records the owner's acceptance of the seller terms on a workspace that has none (spec 045).
/// Returns whether it wrote: an acceptance already recorded is never overwritten, so the moment a
/// workspace's owner first accepted stays the moment on record.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn record_seller_terms(
    tx: &mut PgConnection,
    workspace_id: &str,
    tos_version: &str,
    now: OffsetDateTime,
) -> Result<bool> {
    let updated = sqlx::query(
        "UPDATE workspace SET tos_version = $2, tos_accepted_at = $3
          WHERE id = $1 AND tos_accepted_at IS NULL",
    )
    .bind(workspace_id)
    .bind(tos_version)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    Ok(updated.rows_affected() > 0)
}

/// A workspace by id.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn workspace_by_id(conn: &mut PgConnection, id: &str) -> Result<Option<Workspace>> {
    let row = sqlx::query(concat!(
        "SELECT ",
        workspace_columns!(),
        " FROM workspace w WHERE w.id = $1"
    ))
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.map(|row| read_workspace(&row)).transpose()
}

/// Every workspace a person belongs to, with their role, oldest first.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn workspaces_of(
    conn: &mut PgConnection,
    account_id: &str,
) -> Result<Vec<(Workspace, Role)>> {
    let rows = sqlx::query(concat!(
        "SELECT ",
        workspace_columns!(),
        ", m.role
           FROM workspace_member m JOIN workspace w ON w.id = m.workspace_id
          WHERE m.account_id = $1 AND m.removed_at IS NULL AND m.accepted_at IS NOT NULL
          ORDER BY w.created_at, w.id"
    ))
    .bind(account_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            let role: String = row.try_get("role").map_err(upstream)?;
            let role = Role::parse(&role)
                .ok_or_else(|| EverNowError::internal(format!("unknown workspace role {role}")))?;
            Ok((read_workspace(row)?, role))
        })
        .collect()
}

/// A person's live role in a workspace, or `None` when they are not (or no longer) a member.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn member_role(
    conn: &mut PgConnection,
    workspace_id: &str,
    account_id: &str,
) -> Result<Option<Role>> {
    let role: Option<String> = sqlx::query_scalar(
        "SELECT role FROM workspace_member
          WHERE workspace_id = $1 AND account_id = $2 AND removed_at IS NULL
            AND accepted_at IS NOT NULL",
    )
    .bind(workspace_id)
    .bind(account_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(role.as_deref().and_then(Role::parse))
}

/// One person in a workspace, as the console lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// Their own account.
    pub account_id: String,
    /// Their own mailbox.
    pub email: Option<String>,
    /// Their role.
    pub role: Role,
    /// When they were added.
    pub added_at: OffsetDateTime,
    /// Whether they accepted the invitation; until they do, the role is not live.
    pub accepted: bool,
}

/// The members of a workspace, owner first — invited people included, marked as not yet accepted.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn list_members(conn: &mut PgConnection, workspace_id: &str) -> Result<Vec<Member>> {
    let rows = sqlx::query(
        "SELECT m.account_id, a.email, m.role, m.added_at, m.accepted_at IS NOT NULL AS accepted
           FROM workspace_member m JOIN account a ON a.id = m.account_id
          WHERE m.workspace_id = $1 AND m.removed_at IS NULL
          ORDER BY (m.role = 'owner') DESC, (m.role = 'admin') DESC, m.added_at, m.account_id",
    )
    .bind(workspace_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            let role: String = row.try_get("role").map_err(upstream)?;
            Ok(Member {
                account_id: row.try_get("account_id").map_err(upstream)?,
                email: row.try_get("email").map_err(upstream)?,
                role: Role::parse(&role).ok_or_else(|| {
                    EverNowError::internal(format!("unknown workspace role {role}"))
                })?,
                added_at: row.try_get("added_at").map_err(upstream)?,
                accepted: row.try_get("accepted").map_err(upstream)?,
            })
        })
        .collect()
}

/// Adds a person to a workspace, or changes a live member's role. Never makes an owner — ownership
/// moves only through [`transfer_ownership`], so a workspace is never left with two or none.
///
/// # Errors
/// [`EverNowError::Invalid`] for an owner role or a person without a mailbox; [`EverNowError::Upstream`]
/// on storage failure.
pub async fn put_member(
    tx: &mut PgConnection,
    workspace_id: &str,
    person: &Account,
    role: Role,
    added_by: &str,
    now: OffsetDateTime,
) -> Result<()> {
    if role == Role::Owner {
        return Err(EverNowError::invalid(
            "ownership moves only by a transfer from the current owner",
        ));
    }
    if person.email.is_none() || person.workspace_id.is_some() {
        return Err(EverNowError::invalid(
            "members are people who sign in with their own e-mail; a seller account the workspace owns cannot be a member",
        ));
    }
    // A NEW person (or one re-added after leaving) is an INVITATION: `accepted_at` stays NULL until
    // they accept, signed in as themselves (FR-003). A live member's role change keeps their
    // acceptance. The owner's row is never touched here — the `WHERE` on the conflict arm makes that
    // a property of the statement, so a transfer racing this upsert cannot be undone by it.
    let written = sqlx::query(
        "INSERT INTO workspace_member (workspace_id, account_id, role, added_by, added_at)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (workspace_id, account_id)
         DO UPDATE SET role = EXCLUDED.role,
                       accepted_at = CASE WHEN workspace_member.removed_at IS NULL
                                          THEN workspace_member.accepted_at ELSE NULL END,
                       added_by = CASE WHEN workspace_member.removed_at IS NULL
                                       THEN workspace_member.added_by ELSE EXCLUDED.added_by END,
                       added_at = CASE WHEN workspace_member.removed_at IS NULL
                                       THEN workspace_member.added_at ELSE EXCLUDED.added_at END,
                       removed_at = NULL
          WHERE workspace_member.role <> 'owner'",
    )
    .bind(workspace_id)
    .bind(&person.id)
    .bind(role.token())
    .bind(added_by)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    if written.rows_affected() == 0 {
        return Err(EverNowError::invalid(
            "the owner's role changes only by transferring ownership to another member",
        ));
    }
    Ok(())
}

/// The invitations waiting for `account_id`: workspaces it was added to and has not yet accepted.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn pending_invitations(
    conn: &mut PgConnection,
    account_id: &str,
) -> Result<Vec<(Workspace, Role)>> {
    let rows = sqlx::query(concat!(
        "SELECT ",
        workspace_columns!(),
        ", m.role
           FROM workspace_member m JOIN workspace w ON w.id = m.workspace_id
          WHERE m.account_id = $1 AND m.removed_at IS NULL AND m.accepted_at IS NULL
          ORDER BY m.added_at, w.id"
    ))
    .bind(account_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            let role: String = row.try_get("role").map_err(upstream)?;
            let role = Role::parse(&role)
                .ok_or_else(|| EverNowError::internal(format!("unknown workspace role {role}")))?;
            Ok((read_workspace(row)?, role))
        })
        .collect()
}

/// Accepts an invitation: the person, signed in as themselves, makes their role live (FR-003).
///
/// # Errors
/// [`EverNowError::NotFound`] when there is no pending invitation; [`EverNowError::Upstream`] on storage
/// failure.
pub async fn accept_invitation(
    tx: &mut PgConnection,
    workspace_id: &str,
    account_id: &str,
    now: OffsetDateTime,
) -> Result<Role> {
    let role: Option<String> = sqlx::query_scalar(
        "UPDATE workspace_member SET accepted_at = $3
          WHERE workspace_id = $1 AND account_id = $2 AND removed_at IS NULL
            AND accepted_at IS NULL
      RETURNING role",
    )
    .bind(workspace_id)
    .bind(account_id)
    .bind(now)
    .fetch_optional(&mut *tx)
    .await
    .map_err(upstream)?;
    role.as_deref()
        .and_then(Role::parse)
        .ok_or_else(|| EverNowError::not_found("no pending invitation to that workspace"))
}

/// Removes a live (non-owner) member. A column, never a DELETE.
///
/// # Errors
/// [`EverNowError::NotFound`] when they are not a live member; [`EverNowError::Invalid`] for the owner;
/// [`EverNowError::Upstream`] on storage failure.
pub async fn remove_member(
    tx: &mut PgConnection,
    workspace_id: &str,
    account_id: &str,
    now: OffsetDateTime,
) -> Result<()> {
    // Any row not yet removed — a live member or a pending invitation alike.
    let role: Option<String> = sqlx::query_scalar(
        "SELECT role FROM workspace_member
          WHERE workspace_id = $1 AND account_id = $2 AND removed_at IS NULL",
    )
    .bind(workspace_id)
    .bind(account_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(upstream)?;
    match role.as_deref().and_then(Role::parse) {
        None => Err(EverNowError::not_found("no such member")),
        Some(Role::Owner) => Err(EverNowError::invalid(
            "the owner cannot leave until ownership is transferred to another member",
        )),
        Some(_) => {
            sqlx::query(
                "UPDATE workspace_member SET removed_at = $3
                  WHERE workspace_id = $1 AND account_id = $2 AND removed_at IS NULL",
            )
            .bind(workspace_id)
            .bind(account_id)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(upstream)?;
            Ok(())
        }
    }
}

/// Moves ownership to a live admin; the old owner stays as an admin (a workspace is never ownerless).
///
/// # Errors
/// [`EverNowError::Invalid`] when the target is not a live admin; [`EverNowError::Upstream`] on storage
/// failure.
pub async fn transfer_ownership(
    tx: &mut PgConnection,
    workspace_id: &str,
    from_owner: &str,
    to_admin: &str,
) -> Result<()> {
    if member_role(&mut *tx, workspace_id, to_admin).await? != Some(Role::Admin) {
        return Err(EverNowError::invalid(
            "ownership moves to a current admin of the workspace",
        ));
    }
    // Demote first: the one-owner index would refuse the promotion while two owners existed.
    sqlx::query(
        "UPDATE workspace_member SET role = 'admin'
          WHERE workspace_id = $1 AND account_id = $2 AND role = 'owner'",
    )
    .bind(workspace_id)
    .bind(from_owner)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    sqlx::query(
        "UPDATE workspace_member SET role = 'owner' WHERE workspace_id = $1 AND account_id = $2",
    )
    .bind(workspace_id)
    .bind(to_admin)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    sqlx::query("UPDATE workspace SET owner_account_id = $2 WHERE id = $1")
        .bind(workspace_id)
        .bind(to_admin)
        .execute(&mut *tx)
        .await
        .map_err(upstream)?;
    Ok(())
}

/// A credential as the console lists it — never the token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialSummary {
    /// ULID.
    pub id: String,
    /// The owner's name for it ("ever-ops-hosted").
    pub name: String,
    /// The first characters of the raw value.
    pub prefix: String,
    /// What it may do.
    pub scopes: Vec<Scope>,
    /// Who minted it.
    pub created_by: String,
    /// When.
    pub created_at: OffsetDateTime,
    /// When it was last presented (coalesced to the minute).
    pub last_used_at: Option<OffsetDateTime>,
    /// When it was revoked, if it was.
    pub revoked_at: Option<OffsetDateTime>,
}

/// A freshly minted credential: the raw value leaves the process exactly once.
#[derive(Debug)]
pub struct IssuedCredential {
    /// What the list will show.
    pub summary: CredentialSummary,
    /// The raw credential — show it once, then drop it.
    pub raw: String,
}

/// Who a live credential acts for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialIdentity {
    /// The credential row.
    pub credential_id: String,
    /// Its name, for refusals that say which credential was refused.
    pub name: String,
    /// The workspace it acts for.
    pub workspace: Workspace,
    /// What it may do.
    pub scopes: Vec<Scope>,
}

impl CredentialIdentity {
    /// Whether it holds `scope`.
    #[must_use]
    pub fn holds(&self, scope: Scope) -> bool {
        self.scopes.contains(&scope)
    }
}

fn read_scopes(tokens: &[String]) -> Result<Vec<Scope>> {
    tokens
        .iter()
        .map(|token| {
            Scope::parse(token)
                .ok_or_else(|| EverNowError::internal(format!("unknown workspace scope {token}")))
        })
        .collect()
}

/// Mints a credential (FR-010, FR-012). The caller has already checked that a signed-in OWNER asked,
/// with their second factor; this function cannot know who is asking and does not pretend to.
///
/// # Errors
/// [`EverNowError::Invalid`] for a bad name or an empty scope set; [`EverNowError::Upstream`] on storage
/// failure.
pub async fn mint_credential(
    tx: &mut PgConnection,
    workspace_id: &str,
    name: &str,
    scopes: &[Scope],
    created_by: &str,
    now: OffsetDateTime,
) -> Result<IssuedCredential> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 60 {
        return Err(EverNowError::invalid(
            "give the credential a name of 1–60 characters, so a list of them is one you can revoke from",
        ));
    }
    let mut scopes = scopes.to_vec();
    scopes.sort();
    scopes.dedup();
    if scopes.is_empty() {
        return Err(EverNowError::invalid(
            "choose at least one scope; a credential that may do nothing is not one to hand out",
        ));
    }
    let raw = format!("{CREDENTIAL_PREFIX}{}", mint_token());
    let prefix: String = raw.chars().take(CREDENTIAL_PREFIX_DISPLAY).collect();
    let id = Ulid::new().to_string();
    let tokens: Vec<&str> = scopes.iter().map(|scope| scope.token()).collect();
    sqlx::query(
        "INSERT INTO workspace_credential
             (id, workspace_id, name, token_hash, prefix, scopes, created_by, created_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(&id)
    .bind(workspace_id)
    .bind(name)
    .bind(token_hash(&raw))
    .bind(&prefix)
    .bind(&tokens)
    .bind(created_by)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    Ok(IssuedCredential {
        summary: CredentialSummary {
            id,
            name: name.to_owned(),
            prefix,
            scopes,
            created_by: created_by.to_owned(),
            created_at: now,
            last_used_at: None,
            revoked_at: None,
        },
        raw,
    })
}

/// The workspace behind a raw credential, or `None` for anything else — unknown and revoked answer
/// alike. Stamps `last_used_at` at most once per [`LAST_USED_RESOLUTION`] (FR-015).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn credential_identity(
    conn: &mut PgConnection,
    raw: &str,
    now: OffsetDateTime,
) -> Result<Option<CredentialIdentity>> {
    if !looks_like_credential(raw) {
        return Ok(None);
    }
    let row = sqlx::query(concat!(
        "SELECT c.id AS credential_id, c.name AS credential_name, c.scopes, c.last_used_at, ",
        workspace_columns!(),
        " FROM workspace_credential c JOIN workspace w ON w.id = c.workspace_id
          WHERE c.token_hash = $1 AND c.revoked_at IS NULL"
    ))
    .bind(token_hash(raw))
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    let Some(row) = row else { return Ok(None) };
    let credential_id: String = row.try_get("credential_id").map_err(upstream)?;
    let last_used_at: Option<OffsetDateTime> = row.try_get("last_used_at").map_err(upstream)?;
    if last_used_at.is_none_or(|at| at + LAST_USED_RESOLUTION <= now) {
        sqlx::query("UPDATE workspace_credential SET last_used_at = $2 WHERE id = $1")
            .bind(&credential_id)
            .bind(now)
            .execute(&mut *conn)
            .await
            .map_err(upstream)?;
        // FR-015: a credential's use is on the workspace's audit log — at the same once-a-minute
        // grain as `last_used_at`, so a polling integration writes a row a minute, not a row a
        // request. Writes are audited one by one, each in its own transaction.
        let workspace_id: String = row.try_get("id").map_err(upstream)?;
        sqlx::query(
            "INSERT INTO workspace_audit (workspace_id, actor_kind, actor_id, action, at)
             VALUES ($1, 'credential', $2, $3, $4)",
        )
        .bind(&workspace_id)
        .bind(&credential_id)
        .bind(ACTION_CREDENTIAL_USE)
        .bind(now)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    }
    let tokens: Vec<String> = row.try_get("scopes").map_err(upstream)?;
    Ok(Some(CredentialIdentity {
        credential_id,
        name: row.try_get("credential_name").map_err(upstream)?,
        workspace: read_workspace(&row)?,
        scopes: read_scopes(&tokens)?,
    }))
}

/// Every credential of a workspace, newest first, revoked ones included.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn list_credentials(
    conn: &mut PgConnection,
    workspace_id: &str,
) -> Result<Vec<CredentialSummary>> {
    let rows = sqlx::query(
        "SELECT id, name, prefix, scopes, created_by, created_at, last_used_at, revoked_at
           FROM workspace_credential WHERE workspace_id = $1
          ORDER BY created_at DESC, id DESC",
    )
    .bind(workspace_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            let tokens: Vec<String> = row.try_get("scopes").map_err(upstream)?;
            Ok(CredentialSummary {
                id: row.try_get("id").map_err(upstream)?,
                name: row.try_get("name").map_err(upstream)?,
                prefix: row.try_get("prefix").map_err(upstream)?,
                scopes: read_scopes(&tokens)?,
                created_by: row.try_get("created_by").map_err(upstream)?,
                created_at: row.try_get("created_at").map_err(upstream)?,
                last_used_at: row.try_get("last_used_at").map_err(upstream)?,
                revoked_at: row.try_get("revoked_at").map_err(upstream)?,
            })
        })
        .collect()
}

/// Revokes one credential of a workspace, immediately (FR-014). Idempotent; never a DELETE.
///
/// # Errors
/// [`EverNowError::NotFound`] when the workspace holds no such credential; [`EverNowError::Upstream`] on
/// storage failure.
pub async fn revoke_credential(
    conn: &mut PgConnection,
    workspace_id: &str,
    credential_id: &str,
    now: OffsetDateTime,
) -> Result<()> {
    let found = sqlx::query(
        "UPDATE workspace_credential SET revoked_at = COALESCE(revoked_at, $3)
          WHERE workspace_id = $1 AND id = $2",
    )
    .bind(workspace_id)
    .bind(credential_id)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    if found.rows_affected() == 0 {
        return Err(EverNowError::not_found(
            "no such credential in this workspace",
        ));
    }
    Ok(())
}

/// Who did a workspace write (FR-050).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActorKind {
    /// A signed-in person (owner, admin).
    Session,
    /// A workspace credential.
    Credential,
    /// Staff, through `/v1/staff`.
    Staff,
}

impl ActorKind {
    /// The stored form.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Credential => "credential",
            Self::Staff => "staff",
        }
    }
}

/// Writes one audit row. Call it in the write's own transaction, so a write and its record commit
/// together or not at all. `detail` must never carry a secret.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
#[expect(
    clippy::too_many_arguments,
    reason = "one audit row is these eight facts; a struct would only rename the same eight"
)]
pub async fn audit(
    tx: &mut PgConnection,
    workspace_id: &str,
    actor_kind: ActorKind,
    actor_id: &str,
    action: &str,
    target: Option<&str>,
    detail: &serde_json::Value,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO workspace_audit (workspace_id, actor_kind, actor_id, action, target, detail, at)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(workspace_id)
    .bind(actor_kind.token())
    .bind(actor_id)
    .bind(action)
    .bind(target)
    .bind(detail)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// One audit row as the console reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct AuditRow {
    /// Sequence.
    pub id: i64,
    /// `session`, `credential` or `staff`.
    pub actor_kind: String,
    /// The account or credential id.
    pub actor_id: String,
    /// What was done.
    pub action: String,
    /// To what.
    pub target: Option<String>,
    /// The non-secret particulars.
    pub detail: serde_json::Value,
    /// When.
    pub at: OffsetDateTime,
}

/// The newest audit rows of a workspace, before `before` (a row id) when paging.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn audit_log(
    conn: &mut PgConnection,
    workspace_id: &str,
    before: Option<i64>,
    limit: i64,
) -> Result<Vec<AuditRow>> {
    let rows = sqlx::query(
        "SELECT id, actor_kind, actor_id, action, target, detail, at FROM workspace_audit
          WHERE workspace_id = $1 AND ($2::BIGINT IS NULL OR id < $2)
          ORDER BY id DESC LIMIT $3",
    )
    .bind(workspace_id)
    .bind(before)
    .bind(limit.clamp(1, 200))
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            Ok(AuditRow {
                id: row.try_get("id").map_err(upstream)?,
                actor_kind: row.try_get("actor_kind").map_err(upstream)?,
                actor_id: row.try_get("actor_id").map_err(upstream)?,
                action: row.try_get("action").map_err(upstream)?,
                target: row.try_get("target").map_err(upstream)?,
                detail: row.try_get("detail").map_err(upstream)?,
                at: row.try_get("at").map_err(upstream)?,
            })
        })
        .collect()
}

/// How many audited writes a workspace made in the minute before `now` — of one `action` when
/// given, of every action otherwise. The rate limits read this (FR-021): every write already writes
/// an audit row in its own transaction, so the count is exact across API replicas with no new store.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn writes_in_last_minute(
    conn: &mut PgConnection,
    workspace_id: &str,
    action: Option<&str>,
    now: OffsetDateTime,
) -> Result<i64> {
    sqlx::query_scalar(
        "SELECT count(*)::BIGINT FROM workspace_audit
          WHERE workspace_id = $1 AND at > $2 AND at <= $3
            AND (($4::TEXT IS NULL AND action <> $5) OR action = $4)",
    )
    .bind(workspace_id)
    .bind(now - Duration::minutes(1))
    .bind(now)
    .bind(action)
    .bind(ACTION_CREDENTIAL_USE)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)
}

/// One workspace-owned account, as the API lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnedAccount {
    /// The account id.
    pub id: String,
    /// Its one handle.
    pub handle: Option<String>,
    /// The kind declared at creation.
    pub kind: String,
    /// When it was created.
    pub created_at: OffsetDateTime,
    /// When it was deactivated, if it is.
    pub deactivated_at: Option<OffsetDateTime>,
    /// When staff suspended it, if they did.
    pub suspended_at: Option<OffsetDateTime>,
}

fn read_owned(row: &sqlx::postgres::PgRow) -> Result<OwnedAccount> {
    Ok(OwnedAccount {
        id: row.try_get("id").map_err(upstream)?,
        handle: row.try_get("handle").map_err(upstream)?,
        kind: row.try_get("kind").map_err(upstream)?,
        created_at: row.try_get("created_at").map_err(upstream)?,
        deactivated_at: row.try_get("deactivated_at").map_err(upstream)?,
        suspended_at: row.try_get("suspended_at").map_err(upstream)?,
    })
}

/// The owned-account columns, likewise.
macro_rules! owned_columns {
    () => {
        "a.id, a.handle, r.kind, a.created_at, a.deactivated_at, a.suspended_at"
    };
}

/// A page of a workspace's accounts in creation order, after `cursor` (an account id).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn owned_accounts(
    conn: &mut PgConnection,
    workspace_id: &str,
    cursor: Option<&str>,
    limit: i64,
) -> Result<Vec<OwnedAccount>> {
    let rows = sqlx::query(concat!(
        "SELECT ",
        owned_columns!(),
        " FROM account a JOIN workspace_account_request r
                ON r.workspace_id = a.workspace_id AND r.account_id = a.id
          WHERE a.workspace_id = $1 AND ($2::TEXT IS NULL OR a.id > $2)
          ORDER BY a.id LIMIT $3"
    ))
    .bind(workspace_id)
    .bind(cursor)
    .bind(limit.clamp(1, 200))
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter().map(read_owned).collect()
}

/// One account of a workspace, or `None` — including for an account of ANOTHER workspace, so an id
/// guessed across workspaces is indistinguishable from one that does not exist (FR-013).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn owned_account(
    conn: &mut PgConnection,
    workspace_id: &str,
    account_id: &str,
) -> Result<Option<OwnedAccount>> {
    let row = sqlx::query(concat!(
        "SELECT ",
        owned_columns!(),
        " FROM account a JOIN workspace_account_request r
                ON r.workspace_id = a.workspace_id AND r.account_id = a.id
          WHERE a.workspace_id = $1 AND a.id = $2"
    ))
    .bind(workspace_id)
    .bind(account_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.map(|row| read_owned(&row)).transpose()
}

/// The workspace that owns the account holding `handle`, or `None` for a personal account and for a
/// handle nobody holds.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn workspace_of_account(conn: &mut PgConnection, handle: &str) -> Result<Option<String>> {
    Ok(sqlx::query_scalar::<_, Option<String>>(
        "SELECT workspace_id FROM account WHERE handle = $1",
    )
    .bind(handle)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?
    .flatten())
}

/// How many accounts a workspace owns.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn owned_account_count(conn: &mut PgConnection, workspace_id: &str) -> Result<i64> {
    // The account that holds the workspace's page handle (spec 046) is not a seller account: it
    // is not counted against the limit and not reported as one.
    sqlx::query_scalar(
        "SELECT count(*)::BIGINT FROM account a
          WHERE a.workspace_id = $1
            AND NOT EXISTS (SELECT 1 FROM workspace w WHERE w.page_account_id = a.id)",
    )
    .bind(workspace_id)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)
}

/// The handles of every account a workspace owns, in account order — the sellers whose
/// `seller/{handle}` topics are the workspace's markets. One read for the two places that need the
/// set: the sales read-back's topics and `time.slot_won`'s `first_purchase` (spec 033).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn account_handles(conn: &mut PgConnection, workspace_id: &str) -> Result<Vec<String>> {
    // Sellers only: the page handle (spec 046) names no market, so it has no `seller/{handle}`.
    sqlx::query_scalar(
        "SELECT a.handle FROM account a
          WHERE a.workspace_id = $1 AND a.handle IS NOT NULL
            AND NOT EXISTS (SELECT 1 FROM workspace w WHERE w.page_account_id = a.id)
          ORDER BY a.id",
    )
    .bind(workspace_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)
}

/// A workspace's public page (spec 046): the handle it lives at and the name it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderPage {
    /// The workspace behind it.
    pub workspace_id: String,
    /// The handle the page lives at.
    pub handle: String,
    /// The name it shows — published bytes only. `None` while the name is held for review or was
    /// never set, and then there is no page.
    pub name: Option<String>,
}

/// The page a workspace holds, published or not, or `None` when it holds no page handle.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn page_of(conn: &mut PgConnection, workspace_id: &str) -> Result<Option<ProviderPage>> {
    let row = sqlx::query(
        "SELECT w.id, a.handle, w.page_name
           FROM workspace w JOIN account a ON a.id = w.page_account_id
          WHERE w.id = $1 AND a.handle IS NOT NULL",
    )
    .bind(workspace_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.map(|row| read_page(&row)).transpose()
}

fn read_page(row: &sqlx::postgres::PgRow) -> Result<ProviderPage> {
    Ok(ProviderPage {
        workspace_id: row.try_get("id").map_err(upstream)?,
        handle: row.try_get("handle").map_err(upstream)?,
        name: row.try_get("page_name").map_err(upstream)?,
    })
}

/// Claims `handle` as the workspace's page handle (spec 046), in the caller's transaction.
///
/// The name is held by an account the workspace owns that is not a seller: no creation request
/// row, so no workspace route reaches it, and deactivated from the start, so it takes no sale and
/// no rank. It is claimed through [`crate::claim_handle`], so every rule of a seller's handle —
/// shape, the reserved list, the confusable fold, retirement, uniqueness — is this handle's too.
///
/// Idempotent for the handle the workspace already holds, and refused for a different one: a page
/// handle is an identity, set once.
///
/// # Errors
/// [`EverNowError::Invalid`] for a name the claim refuses, or a workspace that already holds a
/// different page handle; [`EverNowError::NotFound`] for an unknown workspace;
/// [`EverNowError::Upstream`] on storage failure.
pub async fn claim_page_handle(
    tx: &mut PgConnection,
    workspace_id: &str,
    handle: &str,
    now: OffsetDateTime,
) -> Result<()> {
    let held: Option<Option<String>> = sqlx::query_scalar(
        "SELECT a.handle FROM workspace w LEFT JOIN account a ON a.id = w.page_account_id
          WHERE w.id = $1 FOR UPDATE OF w",
    )
    .bind(workspace_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(upstream)?;
    match held {
        None => return Err(EverNowError::not_found("no such workspace")),
        Some(Some(current)) if current == handle => return Ok(()),
        Some(Some(current)) => {
            return Err(EverNowError::invalid(format!(
                "this workspace's page is at `{current}`; a page handle is set once"
            )));
        }
        Some(None) => {}
    }
    let id = Ulid::new().to_string();
    sqlx::query(
        "INSERT INTO account (id, email, workspace_id, created_at, deactivated_at)
         VALUES ($1, NULL, $2, $3, $3)",
    )
    .bind(&id)
    .bind(workspace_id)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    crate::claim_handle(&mut *tx, &id, handle).await?;
    sqlx::query("UPDATE workspace SET page_account_id = $2 WHERE id = $1")
        .bind(workspace_id)
        .bind(&id)
        .execute(&mut *tx)
        .await
        .map_err(upstream)?;
    Ok(())
}

/// Writes the name a workspace's page shows. The caller has screened it (D85): this column holds
/// published bytes only.
///
/// # Errors
/// [`EverNowError::Invalid`] for a name that is empty or over 60 characters;
/// [`EverNowError::NotFound`] for a workspace with no page handle; [`EverNowError::Upstream`] on
/// storage failure.
pub async fn set_page_name(tx: &mut PgConnection, workspace_id: &str, name: &str) -> Result<()> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 60 {
        return Err(EverNowError::invalid(
            "a provider page's name is 1–60 characters",
        ));
    }
    let updated = sqlx::query(
        "UPDATE workspace SET page_name = $2 WHERE id = $1 AND page_account_id IS NOT NULL",
    )
    .bind(workspace_id)
    .bind(name)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    if updated.rows_affected() == 0 {
        return Err(EverNowError::not_found(
            "this workspace holds no page handle to name",
        ));
    }
    Ok(())
}

/// The name of the page at `handle`, written when staff approve a held one (spec 046): the same
/// write as [`set_page_name`], addressed the way a review names its subject.
///
/// # Errors
/// As [`set_page_name`]; [`EverNowError::NotFound`] when no workspace's page is at `handle`.
pub async fn publish_page_name(tx: &mut PgConnection, handle: &str, name: &str) -> Result<()> {
    let workspace_id: Option<String> = sqlx::query_scalar(
        "SELECT w.id FROM workspace w JOIN account a ON a.id = w.page_account_id
          WHERE a.handle = $1",
    )
    .bind(handle)
    .fetch_optional(&mut *tx)
    .await
    .map_err(upstream)?;
    let Some(workspace_id) = workspace_id else {
        return Err(EverNowError::not_found("no provider page at that handle"));
    };
    set_page_name(tx, &workspace_id, name).await
}

/// The PUBLIC page at `handle`: a workspace that holds the handle, has a published name and is not
/// suspended. `None` for everything else, alike — a suspended provider's page answers exactly as a
/// handle with no page does.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn provider_by_handle(
    conn: &mut PgConnection,
    handle: &str,
) -> Result<Option<ProviderPage>> {
    let row = sqlx::query(
        "SELECT w.id, a.handle, w.page_name
           FROM workspace w JOIN account a ON a.id = w.page_account_id
          WHERE a.handle = $1 AND w.page_name IS NOT NULL AND w.suspended_at IS NULL
            AND a.suspended_at IS NULL",
    )
    .bind(handle)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.map(|row| read_page(&row)).transpose()
}

/// The public page of the workspace that owns the seller at `seller_handle`, or `None` — for a
/// personal seller, and for a workspace with no published page.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn provider_of_seller(
    conn: &mut PgConnection,
    seller_handle: &str,
) -> Result<Option<ProviderPage>> {
    let row = sqlx::query(
        "SELECT w.id, p.handle, w.page_name
           FROM account s
           JOIN workspace w ON w.id = s.workspace_id
           JOIN account p ON p.id = w.page_account_id
          WHERE s.handle = $1 AND s.id <> p.id
            AND w.page_name IS NOT NULL AND w.suspended_at IS NULL
            AND p.suspended_at IS NULL",
    )
    .bind(seller_handle)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.map(|row| read_page(&row)).transpose()
}

/// One seller a workspace's page lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageSeller {
    /// Its handle.
    pub handle: String,
    /// The kind declared when its account was created.
    pub kind: String,
    /// How many sellers of that kind the page lists in all, this one included.
    pub of_kind: i64,
}

/// How many sellers of one kind a provider's page reads at a time. A workspace holds up to
/// [`MAX_ACCOUNTS`] accounts, and a public page must not be a read of a thousand cards: past this
/// many of a kind the page says how many more there are, and the API pages them by cursor.
pub const PAGE_SELLERS_PER_KIND: i64 = 200;

/// The sellers a workspace's page lists: every seller account that holds a handle and is neither
/// deactivated nor suspended, in the order they were created within each kind, at most `limit` of
/// a kind — each row carrying how many of its kind there are in all.
///
/// `only` restricts the read to one kind, and `after` (a handle of that workspace) continues past
/// it in creation order: the cursor for a kind with more sellers than one read returns. An unknown
/// `after` continues from the start.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn page_sellers(
    conn: &mut PgConnection,
    workspace_id: &str,
    only: Option<&str>,
    after: Option<&str>,
    limit: i64,
) -> Result<Vec<PageSeller>> {
    let rows = sqlx::query(
        "WITH listed AS (
             SELECT a.handle, r.kind, a.created_at, a.id,
                    count(*) OVER (PARTITION BY r.kind) AS of_kind
               FROM account a
               JOIN workspace_account_request r
                 ON r.workspace_id = a.workspace_id AND r.account_id = a.id
              WHERE a.workspace_id = $1 AND a.handle IS NOT NULL
                AND a.deactivated_at IS NULL AND a.suspended_at IS NULL
                AND ($2::TEXT IS NULL OR r.kind = $2)
         ), ranked AS (
             SELECT l.*, row_number() OVER (PARTITION BY l.kind ORDER BY l.created_at, l.id) AS nth
               FROM listed l
              WHERE $3::TEXT IS NULL
                 OR NOT EXISTS (SELECT 1 FROM listed c WHERE c.handle = $3)
                 OR (l.created_at, l.id)
                    > (SELECT c.created_at, c.id FROM listed c WHERE c.handle = $3)
         )
         SELECT handle, kind, of_kind FROM ranked WHERE nth <= $4
          ORDER BY created_at, id",
    )
    .bind(workspace_id)
    .bind(only)
    .bind(after)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            Ok(PageSeller {
                handle: row.try_get("handle").map_err(upstream)?,
                kind: row.try_get("kind").map_err(upstream)?,
                of_kind: row.try_get("of_kind").map_err(upstream)?,
            })
        })
        .collect()
}

/// What an earlier `POST …/accounts` recorded, found by handle or by idempotency key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRequest {
    /// The handle asked for.
    pub handle: String,
    /// The key it came with.
    pub idempotency_key: String,
    /// The account it created.
    pub account_id: String,
    /// The kind declared.
    pub kind: String,
}

/// The earlier request for `handle`, or for `idempotency_key`, in this workspace.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn earlier_request(
    conn: &mut PgConnection,
    workspace_id: &str,
    handle: &str,
    idempotency_key: &str,
) -> Result<Vec<AccountRequest>> {
    let rows = sqlx::query(
        "SELECT handle, idempotency_key, account_id, kind FROM workspace_account_request
          WHERE workspace_id = $1 AND (handle = $2 OR idempotency_key = $3)",
    )
    .bind(workspace_id)
    .bind(handle)
    .bind(idempotency_key)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            Ok(AccountRequest {
                handle: row.try_get("handle").map_err(upstream)?,
                idempotency_key: row.try_get("idempotency_key").map_err(upstream)?,
                account_id: row.try_get("account_id").map_err(upstream)?,
                kind: row.try_get("kind").map_err(upstream)?,
            })
        })
        .collect()
}

/// Creates a workspace-owned account and claims its one handle (FR-005, FR-008), in the caller's
/// transaction. The caller has already run the claim path's screening; [`crate::claim_handle`] runs
/// the well-formedness, reserved, confusable and retirement checks again inside the transaction, so a
/// name that became unavailable between the two is still refused.
///
/// Returns the new account's id.
///
/// # Errors
/// [`EverNowError::Invalid`] from the claim (a taken, reserved, confusable or retired name);
/// [`EverNowError::Upstream`] on storage failure.
pub async fn create_owned_account(
    tx: &mut PgConnection,
    workspace_id: &str,
    handle: &str,
    kind: &str,
    idempotency_key: &str,
    now: OffsetDateTime,
) -> Result<String> {
    let id = Ulid::new().to_string();
    sqlx::query(
        "INSERT INTO account (id, email, workspace_id, created_at) VALUES ($1, NULL, $2, $3)",
    )
    .bind(&id)
    .bind(workspace_id)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    crate::claim_handle(&mut *tx, &id, handle).await?;
    sqlx::query(
        "INSERT INTO workspace_account_request
             (workspace_id, handle, idempotency_key, account_id, kind, created_at)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(workspace_id)
    .bind(handle)
    .bind(idempotency_key)
    .bind(&id)
    .bind(kind)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    Ok(id)
}

/// Deactivates or reactivates a workspace account (spec 034 US9.2). Returns whether anything
/// changed, so a no-op `PATCH` writes no audit row and emits nothing.
///
/// # Errors
/// [`EverNowError::NotFound`] for an account outside the workspace; [`EverNowError::Upstream`] on storage
/// failure.
pub async fn set_deactivated(
    tx: &mut PgConnection,
    workspace_id: &str,
    account_id: &str,
    deactivated: bool,
    now: OffsetDateTime,
) -> Result<bool> {
    let current: Option<Option<OffsetDateTime>> = sqlx::query_scalar(
        "SELECT deactivated_at FROM account WHERE id = $1 AND workspace_id = $2 FOR UPDATE",
    )
    .bind(account_id)
    .bind(workspace_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(upstream)?;
    let Some(current) = current else {
        return Err(EverNowError::not_found("no such account in this workspace"));
    };
    if current.is_some() == deactivated {
        return Ok(false);
    }
    sqlx::query("UPDATE account SET deactivated_at = $2 WHERE id = $1")
        .bind(account_id)
        .bind(deactivated.then_some(now))
        .execute(&mut *tx)
        .await
        .map_err(upstream)?;
    Ok(true)
}

/// Suspends (or lifts the suspension of) a whole workspace (FR-051): credentials are refused and
/// new sales close; reads stay with the owner. Staff only — the caller holds `account.suspend`.
///
/// # Errors
/// [`EverNowError::NotFound`] for an unknown workspace; [`EverNowError::Upstream`] on storage failure.
pub async fn set_suspended(
    tx: &mut PgConnection,
    workspace_id: &str,
    reason: Option<&str>,
    now: OffsetDateTime,
) -> Result<()> {
    let updated = sqlx::query(
        "UPDATE workspace SET suspended_at = CASE WHEN $2::TEXT IS NULL THEN NULL ELSE $3 END,
                              -- The reason survives a lift: \"why was this workspace suspended in
                              -- March\" must be answerable after the suspension is over.
                              suspended_reason = COALESCE($2, suspended_reason)
          WHERE id = $1",
    )
    .bind(workspace_id)
    .bind(reason)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    if updated.rows_affected() == 0 {
        return Err(EverNowError::not_found("no such workspace"));
    }
    Ok(())
}

/// Who seller-side mail for `account` goes to (FR-046, FR-007).
///
/// A personal seller: their own mailbox, as always. A workspace-owned account has none, so its mail
/// goes to the workspace's owner and admins — never to a missing address, and never to a member,
/// who only reads.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn seller_recipients(conn: &mut PgConnection, account: &Account) -> Result<Vec<String>> {
    if let Some(email) = account.email.as_ref() {
        return Ok(vec![email.clone()]);
    }
    let Some(workspace_id) = account.workspace_id.as_deref() else {
        return Ok(Vec::new());
    };
    manager_recipients(conn, workspace_id).await
}

/// The mailboxes of a workspace's owner and admins — who workspace-level mail goes to: the seller
/// mail of the accounts it owns (FR-046), and a fact about the workspace itself, such as its Gauzy
/// connection needing new credentials (spec 041). Owner first; never a member, who only reads.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn manager_recipients(
    conn: &mut PgConnection,
    workspace_id: &str,
) -> Result<Vec<String>> {
    sqlx::query_scalar(
        "SELECT a.email FROM workspace_member m JOIN account a ON a.id = m.account_id
          WHERE m.workspace_id = $1 AND m.removed_at IS NULL AND m.accepted_at IS NOT NULL
            AND m.role IN ('owner', 'admin') AND a.email IS NOT NULL
          ORDER BY (m.role = 'owner') DESC, m.added_at, a.id",
    )
    .bind(workspace_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scope_round_trips_and_nothing_else_parses() {
        for scope in Scope::ALL {
            assert_eq!(Scope::parse(scope.token()), Some(scope));
        }
        // Known-good control: the parse is not "accept anything".
        assert_eq!(Scope::parse("payouts.write"), None);
        assert_eq!(Scope::parse(""), None);
    }

    #[test]
    fn the_prefix_tells_a_workspace_credential_from_a_key_and_a_session() {
        assert!(looks_like_credential("ever_now_ws_0123"));
        assert!(!looks_like_credential("ever_now_live_0123"));
        assert!(!looks_like_credential("0123abcd"));
    }

    #[test]
    fn only_owner_and_admin_write() {
        assert!(Role::Owner.can_write());
        assert!(Role::Admin.can_write());
        assert!(!Role::Member.can_write());
        for role in [Role::Owner, Role::Admin, Role::Member] {
            assert_eq!(Role::parse(role.token()), Some(role));
        }
        assert_eq!(Role::parse("staff"), None);
    }
}
