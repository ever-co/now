// SPDX-License-Identifier: Apache-2.0
//! One connected account paying many seller accounts (spec 034 FR-026–FR-033, A7) — against the
//! plugin's own schema on real Postgres.
//!
//! The API suite proves the routes over the fake rail's in-memory store; this file proves the SQL
//! the Stripe rail actually runs: the route is read before the account's own payee, a grant is
//! required to route, a grant in use cannot be revoked, and one standing update reaches every
//! routed account. Each assertion carries its control — a personal seller's payout is untouched,
//! an unattached payee is refused with no write.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::too_many_lines,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_payments_api::{PayeeStanding, RailRef};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_payments_stripe::store::{self, RevokeGrant, RouteAccount};
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use ulid::Ulid;

const ENTITY: &str = "ever-technologies-ltd";

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — payout routing decides \
             where sellers' money goes and must not be skipped silently"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — this test requires real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    apply_migrations(
        &pool,
        &MigrationSet {
            schema: ever_now_plugin_payments_stripe::SCHEMA,
            migrations: ever_now_plugin_payments_stripe::MIGRATIONS,
        },
    )
    .await
    .expect("the Stripe plugin's own schema");
    Some(pool)
}

/// A person with a mailbox.
async fn person(conn: &mut PgConnection) -> String {
    let id = Ulid::new().to_string();
    sqlx::query("INSERT INTO account (id, email) VALUES ($1, $2)")
        .bind(&id)
        .bind(format!("{id}@routing.test"))
        .execute(&mut *conn)
        .await
        .expect("a person");
    id
}

/// A workspace owned by `owner`.
async fn workspace(conn: &mut PgConnection, owner: &str) -> String {
    let id = Ulid::new().to_string();
    sqlx::query(
        "INSERT INTO workspace (id, name, owner_account_id, platform_entity, tos_version,
                                tos_accepted_at)
         VALUES ($1, 'Routing test', $2, $3, 'test', now())",
    )
    .bind(&id)
    .bind(owner)
    .bind(ENTITY)
    .execute(&mut *conn)
    .await
    .expect("a workspace");
    id
}

/// A seller account the workspace owns: no mailbox, a handle.
async fn owned(conn: &mut PgConnection, workspace_id: &str) -> String {
    let id = Ulid::new().to_string();
    sqlx::query("INSERT INTO account (id, handle, workspace_id) VALUES ($1, $2, $3)")
        .bind(&id)
        .bind(format!("r{}", id.to_lowercase()))
        .bind(workspace_id)
        .execute(&mut *conn)
        .await
        .expect("an owned account");
    id
}

fn acct() -> String {
    format!("acct_{}", Ulid::new())
}

#[tokio::test]
async fn thirty_accounts_route_to_one_connected_account_and_a_personal_seller_is_untouched() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.unwrap();
    let now = OffsetDateTime::now_utc();
    let owner = person(&mut conn).await;
    let ws = workspace(&mut conn, &owner).await;
    let shared = acct();
    store::remember_payee(&mut conn, ENTITY, &owner, &shared)
        .await
        .unwrap();

    // Without a grant, no route: refused, and nothing written.
    let first = owned(&mut conn, &ws).await;
    assert_eq!(
        store::route_account(&mut conn, ENTITY, &first, &ws, &shared, &owner, now)
            .await
            .unwrap(),
        RouteAccount::NotAttached
    );
    assert_eq!(
        store::account_route(&mut conn, ENTITY, &first)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        store::payee_position(&mut conn, ENTITY, &first)
            .await
            .unwrap(),
        None,
        "a workspace-owned account with no route has nowhere to be paid"
    );

    store::grant_payee(
        &mut conn,
        ENTITY,
        &shared,
        &ws,
        store::GRANT_OWN,
        &owner,
        now,
    )
    .await
    .unwrap();
    // A repeated grant is a no-op, not a second row.
    store::grant_payee(
        &mut conn,
        ENTITY,
        &shared,
        &ws,
        store::GRANT_OWN,
        &owner,
        now,
    )
    .await
    .unwrap();

    let mut accounts = vec![first];
    for _ in 1..30 {
        accounts.push(owned(&mut conn, &ws).await);
    }
    for account in &accounts {
        assert_eq!(
            store::route_account(&mut conn, ENTITY, account, &ws, &shared, &owner, now)
                .await
                .unwrap(),
            RouteAccount::Routed { changed: true }
        );
    }
    assert_eq!(
        store::route_account(&mut conn, ENTITY, &accounts[0], &ws, &shared, &owner, now)
            .await
            .unwrap(),
        RouteAccount::Routed { changed: false },
        "routing where it already goes moves nothing"
    );
    for account in &accounts {
        assert_eq!(
            store::payee_position(&mut conn, ENTITY, account)
                .await
                .unwrap()
                .as_deref(),
            Some(shared.as_str()),
            "every routed account is paid at the one connected account"
        );
    }
    let grants = store::workspace_grants(&mut conn, ENTITY, &ws)
        .await
        .unwrap();
    assert_eq!(grants.len(), 1, "{grants:?}");
    assert_eq!(grants[0].routed_accounts, 30);
    assert_eq!(grants[0].holder_account_id, owner);

    // FR-030: one standing update — the `account.updated` path — is the standing of all thirty.
    store::update_payee_standing(
        &mut conn,
        ENTITY,
        &PayeeStanding {
            position: RailRef::new(ever_now_core::Rail::new("stripe").unwrap(), shared.clone()),
            can_receive: true,
            onboarding_complete: true,
            blocked_reason: None,
            outstanding: Vec::new(),
        },
        now,
    )
    .await
    .unwrap();
    let grants = store::workspace_grants(&mut conn, ENTITY, &ws)
        .await
        .unwrap();
    assert!(grants[0].payee.can_receive, "{grants:?}");

    // The control: a personal seller keeps its own payee: no route, its own position.
    let personal = person(&mut conn).await;
    let own = acct();
    store::remember_payee(&mut conn, ENTITY, &personal, &own)
        .await
        .unwrap();
    assert_eq!(
        store::payee_position(&mut conn, ENTITY, &personal)
            .await
            .unwrap()
            .as_deref(),
        Some(own.as_str())
    );

    // A payee another workspace holds cannot be routed to from this one.
    let other_owner = person(&mut conn).await;
    let other_ws = workspace(&mut conn, &other_owner).await;
    let foreign = acct();
    store::remember_payee(&mut conn, ENTITY, &other_owner, &foreign)
        .await
        .unwrap();
    store::grant_payee(
        &mut conn,
        ENTITY,
        &foreign,
        &other_ws,
        store::GRANT_OWN,
        &other_owner,
        now,
    )
    .await
    .unwrap();
    assert_eq!(
        store::route_account(&mut conn, ENTITY, &accounts[1], &ws, &foreign, &owner, now)
            .await
            .unwrap(),
        RouteAccount::NotAttached
    );
    assert_eq!(
        store::payee_position(&mut conn, ENTITY, &accounts[1])
            .await
            .unwrap()
            .as_deref(),
        Some(shared.as_str()),
        "the refused route moved nothing"
    );

    // FR-033: in use, the grant stays; once nothing routes there, it revokes.
    assert_eq!(
        store::revoke_grant(&mut conn, ENTITY, &shared, &ws, &owner, now)
            .await
            .unwrap(),
        RevokeGrant::InUse(30)
    );
    sqlx::query("DELETE FROM p_payments_stripe.account_payout WHERE connected_account = $1")
        .bind(&shared)
        .execute(&mut *conn)
        .await
        .unwrap();
    assert_eq!(
        store::revoke_grant(&mut conn, ENTITY, &shared, &ws, &owner, now)
            .await
            .unwrap(),
        RevokeGrant::Revoked
    );
    assert_eq!(
        store::revoke_grant(&mut conn, ENTITY, &shared, &ws, &owner, now)
            .await
            .unwrap(),
        RevokeGrant::NotGranted
    );
    assert!(
        store::workspace_grants(&mut conn, ENTITY, &ws)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_seller_of_record_is_registered_only_over_a_position_that_exists() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.unwrap();
    let now = OffsetDateTime::now_utc();
    let staff = person(&mut conn).await;
    let holder = person(&mut conn).await;
    assert_eq!(
        store::register_seller_of_record(&mut conn, ENTITY, &holder, "Ever Ops", &staff, now)
            .await
            .unwrap(),
        None,
        "no payee row, no registration"
    );
    let position = acct();
    store::remember_payee(&mut conn, ENTITY, &holder, &position)
        .await
        .unwrap();
    assert_eq!(
        store::register_seller_of_record(&mut conn, ENTITY, &holder, "Ever Ops", &staff, now)
            .await
            .unwrap()
            .as_deref(),
        Some(position.as_str())
    );
    // A second registration renames; it is one row.
    store::register_seller_of_record(&mut conn, ENTITY, &holder, "Ever Ops (hosted)", &staff, now)
        .await
        .unwrap();
    let registered: Vec<_> = store::sellers_of_record(&mut conn, ENTITY)
        .await
        .unwrap()
        .into_iter()
        .filter(|row| row.payee.connected_account == position)
        .collect();
    assert_eq!(registered.len(), 1);
    assert_eq!(registered[0].label, "Ever Ops (hosted)");
    // Under another entity it is not offered (FR-032).
    assert!(
        store::sellers_of_record(&mut conn, "ever-co-ltd")
            .await
            .unwrap()
            .iter()
            .all(|row| row.payee.connected_account != position)
    );
}
