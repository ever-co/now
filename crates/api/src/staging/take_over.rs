// SPDX-License-Identifier: Apache-2.0
//! `staging take-over`: the owner's take-over of a provisioned workspace, done by staff on a TEST
//! environment (spec 045).
//!
//! # What an owner does, and what this does for one who does not exist
//!
//! A workspace the roster import provisioned sells nothing until its owner has taken it over: they
//! sign in, accept the workspace with the seller terms, enrol a second factor, onboard the payee
//! the workspace's sales are paid to, route each account to it, and resume the listings. On
//! production those are the owner's acts and nothing here touches them.
//!
//! Dev and stage have no owner, so their listings would stay paused for ever and nothing there
//! could be bought. This command does the four acts that have an effect on a sale, as staff:
//!
//! 1. **The seller terms** and the owner's membership, recorded as the accept route records them.
//! 2. **The workspace's own payee**, onboarded for the owner's account on the rail this process
//!    composed (`ever_now_checkout::payouts::onboard_at`, the console route's own call) and granted
//!    to the workspace. On Stripe in test mode that is a real test connected account and a link to
//!    its hosted onboarding, which the command prints: the account can receive once somebody has
//!    walked that link with Stripe's test data. Nothing is invented about its standing — the
//!    report says whether it can receive.
//! 3. **A route** for every seller account the workspace owns, to that payee.
//! 4. **The listings on sale**: every paused listing of an account that is neither deactivated nor
//!    suspended is resumed, the workspace route's own write, with `listing.updated`.
//!
//! The second factor is not enrolled: it protects the owner's own sign-in, and there is none.
//!
//! # One rail call, then one transaction
//!
//! The rail is called first and with no transaction open. Everything this command writes itself —
//! the acceptance, the grant, the routes, the resumes and their audit rows — is then one
//! transaction: a take-over that fails half way leaves the workspace exactly as it was. (The rail
//! call records the owner's receiving position, as it does for the console; a run that fails after
//! it reuses that position.)
//!
//! # Idempotent
//!
//! Each step reads what is there first. A second run accepts nothing twice, reuses the payee,
//! moves no route that already points at it, resumes nothing that is on sale, and writes no audit
//! row for any of it; while the payee cannot receive it prints a fresh onboarding link.

use ever_now_auth::workspace::{self, ActorKind, OwnedAccount, Workspace};
use ever_now_checkout::CheckoutDeps;
use ever_now_checkout::backend::{GrantKind, GrantedPayee, RouteOutcome, payee_id};
use ever_now_checkout::payouts::{OnboardRefusal, StartedFrom, onboard_at};
use ever_now_core::{EverNowError, PlatformEntity};
use ever_now_payments_api::RailRef;
use ever_now_plugin_auction::{listing, store as auction};
use sqlx::{Acquire as _, PgConnection};
use time::OffsetDateTime;

use super::guard::{self, Act};
use super::{StagingError, current_database, failed, find_workspace};
use crate::AppState;

/// The audit actor of every row this command writes.
pub const ACTOR: &str = "cli:staging take-over";

/// How the production guard names this command.
pub const ACT: Act = Act {
    verb: "take over",
    not_on_production: "On production a workspace is taken over by its owner, signed in: they \
                        accept the seller terms and onboard the payee themselves (spec 045). This \
                        command is for test environments, which have no owner session.",
};

/// What the operator asked for.
#[derive(Debug, Clone)]
pub struct Request {
    /// The database the operator believes this is, checked against `current_database()`.
    pub confirm_database: String,
    /// The workspace: its id, or a handle it holds.
    pub workspace: String,
    /// The payee's country, ISO-3166 alpha-2 — what the owner would pick in the console.
    pub country: String,
    /// Put the listings on sale. `false` stops after the routes.
    pub resume: bool,
    /// Compare and report; write nothing, and only READ the rail: whether its key is accepted
    /// and whether it could onboard a payee.
    pub dry_run: bool,
}

/// What one step did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Did {
    /// It was written by this run.
    Done,
    /// It was already so; nothing was written.
    Already,
    /// A dry run: this is what the run would write.
    Would,
}

impl Did {
    const fn word(&self, done: &'static str, would: &'static str) -> &'static str {
        match self {
            Self::Done => done,
            Self::Already => "already",
            Self::Would => would,
        }
    }
}

/// The workspace's own payee after the run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayeeLine {
    /// The payee's public id (`GET /v1/seller-workspace/payees`), once it exists.
    pub id: Option<String>,
    /// Whether this run onboarded and granted it.
    pub step: Did,
    /// Whether the rail says it can receive. `false` until its onboarding is finished at the rail.
    pub can_receive: bool,
    /// The rail's onboarding link, when the payee cannot receive yet and the rail gave one.
    pub onboarding_url: Option<String>,
    /// Why no fresh link could be made for a payee that already existed, when that happened.
    pub link_note: Option<String>,
}

/// What became of one account's listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Listing {
    /// It was paused and is on sale now.
    Resumed,
    /// A dry run: it is paused and the run would put it on sale.
    WouldResume,
    /// It was on sale already.
    Selling,
    /// It is paused and was left so, for the reason given.
    Paused(String),
    /// The account lists nothing.
    None,
}

/// One seller account of the workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountLine {
    /// The account's id.
    pub account_id: String,
    /// Its handle.
    pub handle: Option<String>,
    /// The kind declared when it was created.
    pub kind: String,
    /// Its payout route to the workspace's payee.
    pub route: Did,
    /// Its listing.
    pub listing: Listing,
}

/// What the payment rail said, on reads alone, about onboarding a payee: a dry run's line, so an
/// operator sees before the run that writes whether this process holds a key the rail accepts and
/// whether the rail could create the payee at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RailLine {
    /// The rail this process composed (`stripe`, `fake`).
    pub name: String,
    /// `test` or `live`, when the rail has credentials and that notion.
    pub mode: Option<&'static str>,
    /// `Some(true)` when what was read proves the rail can onboard a payee, `Some(false)` when it
    /// proves it cannot, `None` when the provider gives no read that says.
    pub can_onboard: Option<bool>,
    /// The rail's own sentence about what it read. Never a credential.
    pub detail: String,
}

/// What a take-over did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakeOver {
    /// The database it ran on.
    pub database: String,
    /// Whether it was a dry run.
    pub dry_run: bool,
    /// The workspace's id.
    pub workspace_id: String,
    /// The workspace's name.
    pub workspace_name: String,
    /// The owner's account id. Never an address.
    pub owner_account_id: String,
    /// The owner's membership.
    pub membership: Did,
    /// The seller terms.
    pub terms: Did,
    /// The version of the seller terms on record after the run.
    pub tos_version: String,
    /// The workspace's own payee.
    pub payee: PayeeLine,
    /// Whether the rail charges a sale on the payee's own account (Ever Pay's direct pipe), so a
    /// payee that cannot receive refuses the sale's capture rather than leaving its share owed.
    pub direct_rail: bool,
    /// What the rail said about onboarding a payee, on a dry run; `None` on a run that writes,
    /// which finds out by doing it.
    pub rail: Option<RailLine>,
    /// Every seller account, in creation order.
    pub accounts: Vec<AccountLine>,
}

fn invalid(message: impl Into<String>) -> StagingError {
    StagingError::Invalid(message.into())
}

/// The owner's account: a person, with a mailbox the rail's onboarding is addressed to.
async fn owner_of(
    conn: &mut PgConnection,
    ws: &Workspace,
) -> Result<(ever_now_auth::Account, String), StagingError> {
    let Some(owner) = ever_now_auth::account_by_id(conn, &ws.owner_account_id)
        .await
        .map_err(failed)?
    else {
        return Err(invalid(format!(
            "workspace `{}` names an owner account that does not exist",
            ws.id
        )));
    };
    if owner.suspended_at.is_some() {
        return Err(invalid(format!(
            "the owner's account [{}] is suspended; a suspended account takes nothing over",
            owner.id
        )));
    }
    let Some(email) = owner.email.clone() else {
        return Err(invalid(format!(
            "the owner's account [{}] has no address to onboard a payee with",
            owner.id
        )));
    };
    Ok((owner, email))
}

/// Every seller account the workspace owns, in creation order.
async fn sellers_of(
    conn: &mut PgConnection,
    workspace_id: &str,
) -> Result<Vec<OwnedAccount>, StagingError> {
    let mut all = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let page = workspace::owned_accounts(conn, workspace_id, cursor.as_deref(), 200)
            .await
            .map_err(failed)?;
        let Some(last) = page.last() else {
            return Ok(all);
        };
        cursor = Some(last.id.clone());
        all.extend(page);
    }
}

/// The rail's onboarding for the owner's payee, as the console's route starts it.
async fn onboard(
    state: &AppState,
    deps: &CheckoutDeps,
    owner: &ever_now_auth::Account,
    email: &str,
    country: &str,
    workspace_id: &str,
) -> Result<String, StagingError> {
    let Some(pool) = state.pool.as_ref() else {
        return Err(StagingError::Failed("no database".to_owned()));
    };
    // The console route's own profile address, so the owner who later onboards for real resumes
    // this very position: the rail's idempotency key is derived from it.
    let profile_url = match owner.handle.as_deref() {
        Some(handle) => ever_now_core::profile_url(&deps.web_url, handle),
        None => deps.web_url.clone(),
    };
    let from = StartedFrom::Workspace(workspace_id);
    match onboard_at(pool, deps, &owner.id, &profile_url, email, country, from)
        .await
        .map_err(failed)?
    {
        Ok((url, _expires)) => Ok(url),
        Err(OnboardRefusal::UnsupportedCountry(why)) => Err(invalid(format!(
            "the rail does not pay out in `{country}`: {why}"
        ))),
        // No usable answer: the rail could not be reached, or it answered and the answer could
        // not be read. Either way the outcome AT THE RAIL is not known, so this is a failure and
        // never a refusal. The database is known: the rail is asked first, and nothing was
        // written.
        Err(OnboardRefusal::RailUnavailable(why)) => Err(StagingError::Failed(format!(
            "the payment rail gave no usable answer, and nothing was written to the database: {why}"
        ))),
        // The rail's own words, whole: on Stripe this is where a platform that has not signed up
        // for Connect is told so, and that sentence is the one the operator has to act on. A
        // refusal, not a failure: the rail was asked first, so nothing has been written to the
        // database. What the RAIL kept is the rail's to say, and it does: a refusal that came
        // after the payee's account was created names that account, because no row here will.
        Err(OnboardRefusal::RailRefused(why)) => Err(invalid(format!(
            "the payment rail refused to onboard a payee: {why}"
        ))),
    }
}

/// Where the take-over's own transaction stands on the payee: the position every account is
/// routed to, and what the report says about it.
struct Payee {
    position: RailRef,
    line: PayeeLine,
}

/// The acceptance: the owner's membership and the seller terms, as the accept route records them,
/// with one `member.accept` row when either was written.
async fn accept(
    tx: &mut PgConnection,
    ws: &Workspace,
    owner_id: &str,
    database: &str,
    now: OffsetDateTime,
) -> Result<(Did, Did), StagingError> {
    let membership = match workspace::accept_invitation(tx, &ws.id, owner_id, now).await {
        Ok(_) => Did::Done,
        Err(EverNowError::NotFound(_)) => Did::Already,
        Err(other) => return Err(failed(other)),
    };
    let tos = ever_now_checkout::LEGAL_VERSIONS.tos;
    let terms = if workspace::record_seller_terms(tx, &ws.id, tos, now)
        .await
        .map_err(failed)?
    {
        Did::Done
    } else {
        Did::Already
    };
    if membership == Did::Done || terms == Did::Done {
        let mut detail = serde_json::json!({
            "role": "owner",
            // The route's row is the owner's own. This one is not, and says so: who it was done
            // for, and where.
            "on_behalf_of": owner_id,
            "environment": database,
        });
        if terms == Did::Done {
            detail["tos_version"] = serde_json::json!(tos);
        }
        workspace::audit(
            tx,
            &ws.id,
            ActorKind::Staff,
            ACTOR,
            "member.accept",
            Some(owner_id),
            &detail,
            now,
        )
        .await
        .map_err(failed)?;
    }
    Ok((membership, terms))
}

/// One account's route and listing, in the take-over's transaction.
#[expect(
    clippy::too_many_arguments,
    reason = "one account's two writes: where, for whom, to which payee, and whether to resume"
)]
async fn settle_account(
    tx: &mut PgConnection,
    deps: &CheckoutDeps,
    entity: &PlatformEntity,
    ws: &Workspace,
    payee: &Payee,
    account: &OwnedAccount,
    resume: bool,
    now: OffsetDateTime,
) -> Result<AccountLine, StagingError> {
    let routed = deps
        .backend
        .route_account(tx, entity, &account.id, &ws.id, &payee.position, ACTOR, now)
        .await
        .map_err(failed)?;
    let route = match routed {
        RouteOutcome::Routed { changed: true } => {
            workspace::audit(
                tx,
                &ws.id,
                ActorKind::Staff,
                ACTOR,
                "account.payee",
                Some(&account.id),
                &serde_json::json!({ "payee_id": payee.line.id }),
                now,
            )
            .await
            .map_err(failed)?;
            Did::Done
        }
        RouteOutcome::Routed { changed: false } => Did::Already,
        RouteOutcome::NotAttached => {
            return Err(StagingError::Failed(
                "the workspace's payee was granted and is not attached; nothing was written"
                    .to_owned(),
            ));
        }
    };
    let listing = match account.handle.as_deref() {
        Some(handle) => resume_listing(tx, ws, account, handle, resume, now).await?,
        None => Listing::None,
    };
    Ok(AccountLine {
        account_id: account.id.clone(),
        handle: account.handle.clone(),
        kind: account.kind.clone(),
        route,
        listing,
    })
}

/// Why a paused listing of `account` is left paused, when it is.
fn left_paused(account: &OwnedAccount, resume: bool) -> Option<String> {
    if account.suspended_at.is_some() {
        Some("the account is suspended by staff".to_owned())
    } else if account.deactivated_at.is_some() {
        Some("the account is deactivated".to_owned())
    } else if resume {
        None
    } else {
        Some("--no-resume".to_owned())
    }
}

/// Puts one paused listing on sale: the workspace route's own pause write, its audit row and
/// `listing.updated`.
async fn resume_listing(
    tx: &mut PgConnection,
    ws: &Workspace,
    account: &OwnedAccount,
    handle: &str,
    resume: bool,
    now: OffsetDateTime,
) -> Result<Listing, StagingError> {
    let before = match auction::lock_listing(tx, handle).await {
        Ok(Some(before)) => before,
        Ok(None) => return Ok(Listing::None),
        // A row this build cannot read is not one it may put on sale.
        Err(EverNowError::Invalid(why)) => return Ok(Listing::Paused(why)),
        Err(other) => return Err(failed(other)),
    };
    if !before.paused {
        return Ok(Listing::Selling);
    }
    if let Some(why) = left_paused(account, resume) {
        return Ok(Listing::Paused(why));
    }
    auction::set_paused(tx, handle, false)
        .await
        .map_err(failed)?;
    workspace::audit(
        tx,
        &ws.id,
        ActorKind::Staff,
        ACTOR,
        "account.resume",
        Some(&account.id),
        &serde_json::json!({}),
        now,
    )
    .await
    .map_err(failed)?;
    crate::market::publish_listing_change(tx, handle, Some(&before), listing::Source::Console)
        .await
        .map_err(|(_, why)| StagingError::Failed(why))?;
    Ok(Listing::Resumed)
}

/// What a run would do for `account`, read without writing.
async fn preview_account(
    conn: &mut PgConnection,
    deps: &CheckoutDeps,
    entity: &PlatformEntity,
    payee: Option<&RailRef>,
    account: &OwnedAccount,
    resume: bool,
) -> Result<AccountLine, StagingError> {
    let current = deps
        .backend
        .account_route(conn, entity, &account.id)
        .await
        .map_err(failed)?;
    let route = if payee.is_some() && current.as_ref() == payee {
        Did::Already
    } else {
        Did::Would
    };
    let listing = match account.handle.as_deref() {
        None => Listing::None,
        Some(handle) => match auction::read_listing(conn, handle).await {
            Ok(None) => Listing::None,
            Ok(Some(row)) if !row.paused => Listing::Selling,
            Ok(Some(_)) => {
                left_paused(account, resume).map_or(Listing::WouldResume, Listing::Paused)
            }
            Err(EverNowError::Invalid(why)) => Listing::Paused(why),
            Err(other) => return Err(failed(other)),
        },
    };
    Ok(AccountLine {
        account_id: account.id.clone(),
        handle: account.handle.clone(),
        kind: account.kind.clone(),
        route,
        listing,
    })
}

/// Whether the owner's membership is still pending.
async fn membership_pending(
    conn: &mut PgConnection,
    workspace_id: &str,
    owner_id: &str,
) -> Result<bool, StagingError> {
    let pending: Option<bool> = sqlx::query_scalar(
        "SELECT accepted_at IS NULL FROM workspace_member
          WHERE workspace_id = $1 AND account_id = $2 AND removed_at IS NULL",
    )
    .bind(workspace_id)
    .bind(owner_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(failed)?;
    Ok(pending.unwrap_or(false))
}

/// Everything a take-over reads before it decides anything: the guard has passed, and nothing has
/// been written.
struct Ready<'a> {
    database: String,
    country: String,
    ws: Workspace,
    owner: ever_now_auth::Account,
    email: String,
    deps: &'a CheckoutDeps,
    entity: PlatformEntity,
    accounts: Vec<OwnedAccount>,
    /// The workspace's own payee, when it holds one already.
    own: Option<GrantedPayee>,
}

/// The guard, then every read and refusal that concerns the run as a whole.
async fn prepare<'a, I>(
    state: &'a AppState,
    conn: &mut PgConnection,
    database: &str,
    request: &Request,
    environment: I,
) -> Result<Ready<'a>, StagingError>
where
    I: IntoIterator<Item = (String, String)>,
{
    let database = database.to_owned();
    guard::check(&database, &request.confirm_database, &ACT).map_err(StagingError::Refused)?;
    guard::live_key(environment, &ACT).map_err(StagingError::Refused)?;

    let country = request.country.trim().to_ascii_uppercase();
    if country.len() != 2 || !country.chars().all(|c| c.is_ascii_alphabetic()) {
        return Err(invalid(
            "--country must be a two-letter ISO-3166 code, e.g. US",
        ));
    }
    let ws = find_workspace(conn, &database, &request.workspace).await?;
    let (owner, email) = owner_of(conn, &ws).await?;
    let Some(deps) = state.checkout.as_ref() else {
        return Err(invalid(
            "this process has no payment rail, so there is nothing to onboard a payee on. Run it \
             where the API runs (its pod has EVER_NOW_RAIL and the rail's test keys)",
        ));
    };
    let entity = PlatformEntity::new(ws.platform_entity.clone()).map_err(failed)?;
    if entity != deps.scope.platform_entity {
        return Err(invalid(format!(
            "this workspace contracts with `{entity}`, and this deployment onboards payees for \
             `{}` only",
            deps.scope.platform_entity
        )));
    }
    let accounts = sellers_of(conn, &ws.id).await?;
    let own = deps
        .backend
        .workspace_payees(conn, &entity, &ws.id)
        .await
        .map_err(failed)?
        .into_iter()
        .find(|payee| payee.kind == GrantKind::Own);
    Ok(Ready {
        database,
        country,
        ws,
        owner,
        email,
        deps,
        entity,
        accounts,
        own,
    })
}

/// A dry run: what the take-over would write, read without writing. The rail is read too (the
/// [`RailLine`] says what it answered) and asked to create or change nothing.
async fn preview(
    conn: &mut PgConnection,
    ready: Ready<'_>,
    resume: bool,
) -> Result<TakeOver, StagingError> {
    let position = ready
        .own
        .as_ref()
        .map(|payee| payee.record.position.clone());
    let mut accounts = Vec::with_capacity(ready.accounts.len());
    for account in &ready.accounts {
        accounts.push(
            preview_account(
                conn,
                ready.deps,
                &ready.entity,
                position.as_ref(),
                account,
                resume,
            )
            .await?,
        );
    }
    let pending = membership_pending(conn, &ready.ws.id, &ready.owner.id).await?;
    // Reads only: nothing is created, changed or charged at the provider. What comes back is
    // what the operator needs before the run that does create something there.
    let read = ready
        .deps
        .backend
        .rail()
        .payee_readiness(&ready.entity)
        .await;
    let rail = RailLine {
        name: ready.deps.scope.rail.to_string(),
        mode: read.mode.map(ever_now_payments_api::RailMode::as_str),
        can_onboard: read.can_onboard,
        detail: read.detail,
    };
    let direct_rail = charges_on_the_payees_account(ready.deps);
    Ok(TakeOver {
        database: ready.database,
        dry_run: true,
        direct_rail,
        rail: Some(rail),
        membership: if pending { Did::Would } else { Did::Already },
        terms: if ready.ws.tos_accepted_at.is_some() {
            Did::Already
        } else {
            Did::Would
        },
        tos_version: ready
            .ws
            .tos_version
            .clone()
            .unwrap_or_else(|| ever_now_checkout::LEGAL_VERSIONS.tos.to_owned()),
        payee: PayeeLine {
            id: position
                .as_ref()
                .map(|position| payee_id(&ready.entity, position)),
            step: if ready.own.is_some() {
                Did::Already
            } else {
                Did::Would
            },
            can_receive: ready
                .own
                .as_ref()
                .is_some_and(|payee| payee.record.can_receive),
            onboarding_url: None,
            link_note: None,
        },
        workspace_id: ready.ws.id,
        workspace_name: ready.ws.name,
        owner_account_id: ready.owner.id,
        accounts,
    })
}

/// The workspace's own payee in the take-over's transaction: the one it holds, or the position
/// the rail call just recorded for the owner, granted to the workspace and audited.
async fn grant(
    tx: &mut PgConnection,
    ready: &Ready<'_>,
    can_receive: bool,
    onboarding_url: Option<String>,
    link_note: Option<String>,
    now: OffsetDateTime,
) -> Result<Payee, StagingError> {
    if let Some(held) = &ready.own {
        return Ok(Payee {
            line: PayeeLine {
                id: Some(payee_id(&ready.entity, &held.record.position)),
                step: Did::Already,
                can_receive,
                onboarding_url,
                link_note,
            },
            position: held.record.position.clone(),
        });
    }
    let record = ready
        .deps
        .backend
        .payee(tx, &ready.entity, &ready.owner.id)
        .await
        .map_err(failed)?
        .ok_or_else(|| {
            StagingError::Failed(
                "the rail answered with an onboarding link but no receiving position was \
                 recorded; nothing was written"
                    .to_owned(),
            )
        })?;
    ready
        .deps
        .backend
        .grant_payee(
            tx,
            &ready.entity,
            &record.position,
            &ready.ws.id,
            GrantKind::Own,
            &ready.owner.id,
            now,
        )
        .await
        .map_err(failed)?;
    let id = payee_id(&ready.entity, &record.position);
    workspace::audit(
        tx,
        &ready.ws.id,
        ActorKind::Staff,
        ACTOR,
        "payee.onboard",
        Some(&id),
        &serde_json::json!({
            "kind": GrantKind::Own.token(),
            "country": ready.country,
            "on_behalf_of": ready.owner.id,
            "environment": ready.database,
        }),
        now,
    )
    .await
    .map_err(failed)?;
    Ok(Payee {
        line: PayeeLine {
            id: Some(id),
            step: Did::Done,
            can_receive: record.can_receive,
            onboarding_url,
            link_note,
        },
        position: record.position,
    })
}

/// Whether the payee the workspace already holds can receive, as the rail says NOW.
///
/// The stored standing is a copy the rail's notifications keep up to date, and a console page may
/// serve it a few minutes old. This command's one line about the payee is what an operator acts
/// on — walk the onboarding, or not — so it asks the rail, and stores what it heard as any reader
/// would. A rail that does not answer leaves the stored copy standing: the report then says
/// "cannot receive", which sends the operator to the link, never past it.
async fn receives_now(
    state: &AppState,
    ready: &Ready<'_>,
    held: &GrantedPayee,
    now: OffsetDateTime,
) -> Result<bool, StagingError> {
    if held.record.can_receive {
        return Ok(true);
    }
    let Ok(read) = ready
        .deps
        .backend
        .rail()
        .payee_standing(&ready.entity, &held.record.position)
        .await
    else {
        return Ok(false);
    };
    let Some(pool) = state.pool.as_ref() else {
        return Ok(read.can_receive);
    };
    let mut conn = pool.acquire().await.map_err(failed)?;
    ready
        .deps
        .backend
        .update_payee(&mut conn, &ready.entity, &read, now)
        .await
        .map_err(failed)?;
    Ok(read.can_receive)
}

/// Takes a workspace over as staff. `environment` is the process environment
/// (`std::env::vars()`), read only by [`guard::live_key`].
///
/// # Errors
/// As [`take_over_on`].
pub async fn take_over<I>(
    state: &AppState,
    request: &Request,
    environment: I,
) -> Result<TakeOver, StagingError>
where
    I: IntoIterator<Item = (String, String)>,
{
    let Some(pool) = state.pool.as_ref() else {
        return Err(StagingError::Failed("no database".to_owned()));
    };
    let database = {
        let mut conn = pool.acquire().await.map_err(failed)?;
        current_database(&mut conn).await?
    };
    take_over_on(state, &database, request, environment).await
}

/// [`take_over`] with the database's name supplied, so a test can state "this connection is to
/// `ever_now_prod`" and assert that nothing was written.
///
/// The guard runs first, on `database` and `environment` alone: a refusal reads no workspace,
/// calls no rail and writes no row.
///
/// A dry run writes nothing either, here or at the rail. It does READ the rail
/// ([`RailLine`]): whether the key is accepted, and whether a payee could be onboarded.
///
/// # Errors
/// [`StagingError::Refused`] from the production guard, with nothing read or written;
/// [`StagingError::Invalid`] for a request that cannot be honoured — no such workspace, a
/// suspended one, an owner with no address, no payment rail in this process, a country the rail
/// does not pay out in, a rail that refuses to onboard a payee (its own message is the refusal's,
/// and names an account the rail created before it refused) — with nothing written to the
/// database; [`StagingError::Failed`] when the database fails or the rail gives no usable answer
/// (unreachable, or an answer that could not be read), and then the take-over's transaction did
/// not commit.
pub async fn take_over_on<I>(
    state: &AppState,
    database: &str,
    request: &Request,
    environment: I,
) -> Result<TakeOver, StagingError>
where
    I: IntoIterator<Item = (String, String)>,
{
    let Some(pool) = state.pool.as_ref() else {
        return Err(StagingError::Failed("no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(failed)?;
    let ready = prepare(state, &mut conn, database, request, environment).await?;
    if request.dry_run {
        return preview(&mut conn, ready, request.resume).await;
    }

    // The rail first, and with no connection held across it: a refusal leaves nothing written.
    drop(conn);
    let now = OffsetDateTime::now_utc();
    let has_payee = ready.own.is_some();
    let can_receive = match &ready.own {
        Some(held) => receives_now(state, &ready, held, now).await?,
        None => false,
    };
    let (onboarding_url, link_note) = if can_receive {
        (None, None)
    } else {
        match onboard(
            state,
            ready.deps,
            &ready.owner,
            &ready.email,
            &ready.country,
            &ready.ws.id,
        )
        .await
        {
            Ok(url) => (Some(url), None),
            // The payee is there already; only a fresh link is missing, and that stops nothing.
            Err(error) if has_payee => (None, Some(error.to_string())),
            Err(error) => return Err(error),
        }
    };

    let mut conn = pool.acquire().await.map_err(failed)?;
    let mut tx = conn.begin().await.map_err(failed)?;
    let (membership, terms) =
        accept(&mut tx, &ready.ws, &ready.owner.id, &ready.database, now).await?;
    let payee = grant(&mut tx, &ready, can_receive, onboarding_url, link_note, now).await?;
    let mut accounts = Vec::with_capacity(ready.accounts.len());
    for account in &ready.accounts {
        accounts.push(
            settle_account(
                &mut tx,
                ready.deps,
                &ready.entity,
                &ready.ws,
                &payee,
                account,
                request.resume,
                now,
            )
            .await?,
        );
    }
    tx.commit().await.map_err(failed)?;

    let direct_rail = charges_on_the_payees_account(ready.deps);
    Ok(TakeOver {
        database: ready.database,
        dry_run: false,
        direct_rail,
        workspace_id: ready.ws.id,
        workspace_name: ready.ws.name,
        owner_account_id: ready.owner.id,
        membership,
        terms,
        tos_version: ever_now_checkout::LEGAL_VERSIONS.tos.to_owned(),
        payee: payee.line,
        rail: None,
        accounts,
    })
}

/// Whether this process's rail charges a sale on the payee's own account. Only Ever Pay's direct
/// pipe does, and the API names it the same way elsewhere (`meter.rs`, `webhooks.rs`).
fn charges_on_the_payees_account(deps: &ever_now_checkout::CheckoutDeps) -> bool {
    deps.scope.rail.as_str() == "ever-pay"
}

/// The payee's standing, said as what it means for a sale on this rail.
///
/// A rail that holds the money (Stripe here) completes a sale and keeps the sellers' share owed
/// until the payee can receive. A rail that charges on the payee's own account has nowhere to put
/// the money until then: the sale's capture is refused and its block voided.
const fn standing_line(can_receive: bool, direct_rail: bool) -> &'static str {
    match (can_receive, direct_rail) {
        (true, _) => "payee standing: can receive",
        (false, false) => {
            "payee standing: CANNOT RECEIVE YET. Sales complete and the sellers' share stays \
             owed until the rail's onboarding is finished"
        }
        (false, true) => {
            "payee standing: CANNOT RECEIVE YET. This rail charges on the payee's own account, \
             so every sale's capture is refused and its block voided until the rail's \
             onboarding is finished"
        }
    }
}

impl RailLine {
    /// The dry run's one line about the rail: its name, whether its key is a test key, and the
    /// answer to "can it onboard a payee" as yes, NO or NOT PROVEN, with the rail's own reason.
    #[must_use]
    pub fn render(&self) -> String {
        let key = match self.mode {
            Some("test") => "TEST key",
            Some(_) => "LIVE key",
            None => "no key this rail can name",
        };
        let answer = match self.can_onboard {
            Some(true) => "yes",
            Some(false) => "NO",
            None => "NOT PROVEN",
        };
        format!(
            "rail: {}, {key}. Can it onboard a payee: {answer} — {}",
            self.name, self.detail
        )
    }
}

impl TakeOver {
    /// How many accounts' listings are on sale after the run.
    #[must_use]
    pub fn selling(&self) -> usize {
        self.accounts
            .iter()
            .filter(|account| matches!(account.listing, Listing::Resumed | Listing::Selling))
            .count()
    }

    /// How many rows the run wrote something for: `0` on a second run, and on a dry run.
    #[must_use]
    pub fn changes(&self) -> usize {
        let steps = [&self.membership, &self.terms, &self.payee.step]
            .into_iter()
            .filter(|step| **step == Did::Done)
            .count();
        steps
            + self
                .accounts
                .iter()
                .map(|account| {
                    usize::from(account.route == Did::Done)
                        + usize::from(account.listing == Listing::Resumed)
                })
                .sum::<usize>()
    }

    /// What the operator reads. It names accounts by id and handle and never prints an address.
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = vec![
            format!("database: {}", self.database),
            format!(
                "workspace: {} ({}){}",
                self.workspace_id,
                self.workspace_name,
                if self.dry_run {
                    " — DRY RUN: nothing was written, and the rail was only read"
                } else {
                    ""
                }
            ),
            format!("owner: account [{}]", self.owner_account_id),
            format!(
                "membership: {}",
                self.membership
                    .word("accepted for the owner, by staff", "would be accepted")
            ),
            format!(
                "seller terms: {} (version {})",
                self.terms
                    .word("accepted for the owner, by staff", "would be accepted"),
                self.tos_version
            ),
            format!(
                "payee: {}{}",
                self.payee.step.word(
                    "onboarded on the rail and granted to the workspace",
                    "would be onboarded on the rail and granted to the workspace"
                ),
                self.payee
                    .id
                    .as_ref()
                    .map(|id| format!(" [{id}]"))
                    .unwrap_or_default()
            ),
        ];
        if self.payee.id.is_some() {
            out.push(standing_line(self.payee.can_receive, self.direct_rail).to_owned());
        }
        if let Some(rail) = &self.rail {
            out.push(rail.render());
        }
        if let Some(url) = &self.payee.onboarding_url {
            out.push(format!(
                "onboarding link (the rail's TEST onboarding; it expires, and a re-run prints a \
                 new one): {url}"
            ));
        }
        if let Some(note) = &self.payee.link_note {
            out.push(format!("no fresh onboarding link: {note}"));
        }
        let count = |wanted: fn(&AccountLine) -> bool| {
            self.accounts.iter().filter(|line| wanted(line)).count()
        };
        out.push(format!(
            "accounts: {} — routed {} ({} already{}); listings resumed {} ({} already selling{}, \
             {} left paused, {} with no listing)",
            self.accounts.len(),
            count(|line| line.route == Did::Done),
            count(|line| line.route == Did::Already),
            match count(|line| line.route == Did::Would) {
                0 => String::new(),
                would => format!(", {would} would be"),
            },
            count(|line| line.listing == Listing::Resumed),
            count(|line| line.listing == Listing::Selling),
            match count(|line| line.listing == Listing::WouldResume) {
                0 => String::new(),
                would => format!(", {would} would be resumed"),
            },
            count(|line| matches!(line.listing, Listing::Paused(_))),
            count(|line| line.listing == Listing::None),
        ));
        for account in &self.accounts {
            let listing = match &account.listing {
                Listing::Resumed => "resumed: selling".to_owned(),
                Listing::WouldResume => "would be resumed".to_owned(),
                Listing::Selling => "selling".to_owned(),
                Listing::Paused(why) => format!("paused ({why})"),
                Listing::None => "no listing".to_owned(),
            };
            out.push(format!(
                "  {:<28} {:<6} route {:<8} {listing}",
                account.handle.as_deref().unwrap_or(&account.account_id),
                account.kind,
                account.route.word("set", "to set"),
            ));
        }
        out.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::{RailLine, standing_line};

    /// On a rail that holds the money a payee that cannot receive leaves the share owed; on Ever
    /// Pay's direct pipe the same payee refuses the sale. The line says which, and never claims a
    /// sale completes where it cannot.
    #[test]
    fn the_standing_line_says_what_a_payee_that_cannot_receive_means_on_this_rail() {
        assert_eq!(standing_line(true, false), "payee standing: can receive");
        assert_eq!(standing_line(true, true), "payee standing: can receive");
        let held = standing_line(false, false);
        assert!(
            held.contains("CANNOT RECEIVE YET") && held.contains("stays owed"),
            "{held}"
        );
        let direct = standing_line(false, true);
        assert!(direct.contains("CANNOT RECEIVE YET"), "{direct}");
        assert!(direct.contains("capture is refused"), "{direct}");
        assert!(!direct.contains("Sales complete"), "{direct}");
    }

    fn line(mode: Option<&'static str>, can_onboard: Option<bool>, detail: &str) -> RailLine {
        RailLine {
            name: "stripe".to_owned(),
            mode,
            can_onboard,
            detail: detail.to_owned(),
        }
    }

    /// The three answers a dry run can give about the rail read apart at a glance, and a key that
    /// is not a test key is never called one.
    #[test]
    fn the_rail_line_says_yes_no_or_not_proven_and_names_the_key_it_has() {
        assert_eq!(
            line(Some("test"), Some(true), "a connected account exists").render(),
            "rail: stripe, TEST key. Can it onboard a payee: yes — a connected account exists"
        );
        assert_eq!(
            line(Some("test"), None, "no read says").render(),
            "rail: stripe, TEST key. Can it onboard a payee: NOT PROVEN — no read says"
        );
        assert_eq!(
            line(Some("test"), Some(false), "the key was refused").render(),
            "rail: stripe, TEST key. Can it onboard a payee: NO — the key was refused"
        );
        assert!(
            line(Some("live"), None, "x")
                .render()
                .starts_with("rail: stripe, LIVE key.")
        );
        assert!(
            line(None, None, "x")
                .render()
                .starts_with("rail: stripe, no key this rail can name.")
        );
    }
}
