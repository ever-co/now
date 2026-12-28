// SPDX-License-Identifier: Apache-2.0
//! One Ever Pay payee charged for many seller accounts (spec 034 FR-026–FR-033 on the direct pipe,
//! FR-026a–FR-029c) — against the plugin's own schema on real Postgres.
//!
//! The same shape as the Stripe rail's `payee_routing.rs`, over `p_payments_ever_pay`: the route is
//! read before the account's own payee, a grant is required to route, a grant in use cannot be
//! revoked, one standing update reaches every routed account, and a payee with no `party` row
//! cannot be granted at all. Each assertion carries its control — a personal seller is charged on
//! its own payee, an unattached payee is refused with no write.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::too_many_lines,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_payments_ever_pay::store::{
    self, RevokeGrant, Role, RouteAccount, StandingUpdate,
};
use ever_now_plugin_payments_ever_pay::{MIGRATIONS, SCHEMA};
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use ulid::Ulid;

const ENTITY: &str = "ever-technologies-ltd";

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — payee routing decides \
             whose account a sale is charged on and must not be skipped silently"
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
            schema: SCHEMA,
            migrations: MIGRATIONS,
        },
    )
    .await
    .expect("the Ever Pay plugin's own schema");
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

fn pye() -> String {
    format!("pye_{}", Ulid::new())
}

/// The account's own payee party, as the onboarding records it.
async fn payee(conn: &mut PgConnection, account: &str) -> String {
    let party = pye();
    store::remember_party(conn, ENTITY, Role::Payee, account, &party)
        .await
        .unwrap();
    party
}

#[tokio::test]
async fn thirty_accounts_route_to_one_payee_and_a_personal_seller_is_untouched() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.unwrap();
    let now = OffsetDateTime::now_utc();
    let owner = person(&mut conn).await;
    let ws = workspace(&mut conn, &owner).await;
    let shared = payee(&mut conn, &owner).await;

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
        "a workspace-owned account with no route has no payee to be charged on"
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
            "every routed account is charged on the one payee"
        );
    }
    let grants = store::workspace_grants(&mut conn, ENTITY, &ws)
        .await
        .unwrap();
    assert_eq!(grants.len(), 1, "{grants:?}");
    assert_eq!(grants[0].routed_accounts, 30);
    assert_eq!(
        grants[0].payee.account_id, owner,
        "the holder is who connected it"
    );
    assert_eq!(grants[0].kind, store::GRANT_OWN);

    // FR-030: one standing update is the standing of all thirty.
    store::update_standing(
        &mut conn,
        ENTITY,
        &StandingUpdate {
            party_id: &shared,
            can_receive: true,
            onboarding_complete: true,
            blocked_reason: None,
            outstanding: &[],
        },
        now,
    )
    .await
    .unwrap();
    let grants = store::workspace_grants(&mut conn, ENTITY, &ws)
        .await
        .unwrap();
    assert!(grants[0].payee.can_receive, "{grants:?}");

    // The control: a personal seller keeps its own payee: no route, its own party.
    let personal = person(&mut conn).await;
    let own = payee(&mut conn, &personal).await;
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
    let foreign = payee(&mut conn, &other_owner).await;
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
    sqlx::query("DELETE FROM p_payments_ever_pay.account_payout WHERE party_id = $1")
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
async fn a_payee_without_a_party_row_cannot_be_granted_and_a_payer_is_not_a_payee() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.unwrap();
    let now = OffsetDateTime::now_utc();
    let owner = person(&mut conn).await;
    let ws = workspace(&mut conn, &owner).await;

    // A payee id nobody connected: the foreign key refuses the grant.
    let named_by_hand = pye();
    assert!(
        store::grant_payee(
            &mut conn,
            ENTITY,
            &named_by_hand,
            &ws,
            store::GRANT_OWN,
            &owner,
            now
        )
        .await
        .is_err(),
        "a grant needs a payee party that exists"
    );

    // A PAYER party with that id is not a payee either: the key names the role.
    let buyer = person(&mut conn).await;
    let payer_party = pye();
    store::remember_party(&mut conn, ENTITY, Role::Payer, &buyer, &payer_party)
        .await
        .unwrap();
    assert!(
        store::grant_payee(
            &mut conn,
            ENTITY,
            &payer_party,
            &ws,
            store::GRANT_OWN,
            &owner,
            now
        )
        .await
        .is_err(),
        "a payer's party cannot be granted as a payee"
    );

    // The control: the same call over a real payee party succeeds.
    let real = payee(&mut conn, &owner).await;
    store::grant_payee(&mut conn, ENTITY, &real, &ws, store::GRANT_OWN, &owner, now)
        .await
        .unwrap();
    assert_eq!(
        store::workspace_grants(&mut conn, ENTITY, &ws)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn a_seller_of_record_is_registered_only_over_a_payee_that_exists() {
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
        "no payee party, no registration"
    );
    let party = payee(&mut conn, &holder).await;
    assert_eq!(
        store::register_seller_of_record(&mut conn, ENTITY, &holder, "Ever Ops", &staff, now)
            .await
            .unwrap()
            .as_deref(),
        Some(party.as_str())
    );
    // A second registration renames; it is one row.
    store::register_seller_of_record(&mut conn, ENTITY, &holder, "Ever Ops (hosted)", &staff, now)
        .await
        .unwrap();
    let registered: Vec<_> = store::sellers_of_record(&mut conn, ENTITY)
        .await
        .unwrap()
        .into_iter()
        .filter(|row| row.payee.party_id == party)
        .collect();
    assert_eq!(registered.len(), 1);
    assert_eq!(registered[0].label, "Ever Ops (hosted)");
    // Under another entity it is not offered (FR-032).
    assert!(
        store::sellers_of_record(&mut conn, "ever-co-ltd")
            .await
            .unwrap()
            .iter()
            .all(|row| row.payee.party_id != party)
    );
}

/// The transfer of a sale captured before its account was rerouted (spec 034 FR-029a): the flow's
/// payee stays reachable for the account — through its workspace's grant, even once revoked —
/// while a payee the account never had is not.
#[tokio::test]
async fn a_rerouted_account_can_still_be_reported_on_the_payee_its_sale_was_charged_on() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.unwrap();
    let now = OffsetDateTime::now_utc();
    let owner = person(&mut conn).await;
    let ws = workspace(&mut conn, &owner).await;
    let first = payee(&mut conn, &owner).await;
    let second_holder = person(&mut conn).await;
    let second = payee(&mut conn, &second_holder).await;
    for party in [&first, &second] {
        store::grant_payee(&mut conn, ENTITY, party, &ws, store::GRANT_OWN, &owner, now)
            .await
            .unwrap();
    }
    let seller = owned(&mut conn, &ws).await;

    // Charged while routed to the first payee: that is where the capture looks first.
    store::route_account(&mut conn, ENTITY, &seller, &ws, &first, &owner, now)
        .await
        .unwrap();
    assert_eq!(
        store::payee_position(&mut conn, ENTITY, &seller)
            .await
            .unwrap()
            .as_deref(),
        Some(first.as_str())
    );

    // Rerouted before the transfer, and the first grant revoked once nothing routes there.
    store::route_account(&mut conn, ENTITY, &seller, &ws, &second, &owner, now)
        .await
        .unwrap();
    assert_eq!(
        store::revoke_grant(&mut conn, ENTITY, &first, &ws, &owner, now)
            .await
            .unwrap(),
        RevokeGrant::Revoked
    );
    assert!(
        store::payee_reachable_for_account(&mut conn, ENTITY, &first, &seller)
            .await
            .unwrap(),
        "the payee the sale was charged on stays reachable after a reroute and a revoke"
    );
    assert!(
        store::payee_reachable_for_account(&mut conn, ENTITY, &second, &seller)
            .await
            .unwrap()
    );

    // The control: a payee another workspace holds was never this account's.
    let stranger = person(&mut conn).await;
    let other_ws = workspace(&mut conn, &stranger).await;
    let foreign = payee(&mut conn, &stranger).await;
    store::grant_payee(
        &mut conn,
        ENTITY,
        &foreign,
        &other_ws,
        store::GRANT_OWN,
        &stranger,
        now,
    )
    .await
    .unwrap();
    assert!(
        !store::payee_reachable_for_account(&mut conn, ENTITY, &foreign, &seller)
            .await
            .unwrap(),
        "a payee of another workspace is not reachable"
    );

    // A personal seller: its own payee is reachable, nobody else's own payee is.
    let personal = person(&mut conn).await;
    let own = payee(&mut conn, &personal).await;
    assert!(
        store::payee_reachable_for_account(&mut conn, ENTITY, &own, &personal)
            .await
            .unwrap()
    );
    assert!(
        !store::payee_reachable_for_account(&mut conn, ENTITY, &own, &seller)
            .await
            .unwrap()
    );
    // And under another entity nothing is.
    assert!(
        !store::payee_reachable_for_account(&mut conn, "ever-co-ltd", &first, &seller)
            .await
            .unwrap()
    );
}
