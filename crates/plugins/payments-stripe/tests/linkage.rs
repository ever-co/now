// SPDX-License-Identifier: Apache-2.0
//! FR-040's linkage, and FR-041's consequence: a seller paying themselves earns nothing for it.
//!
//! # The failure mode this file is built against
//!
//! A linkage rule that finds nothing looks exactly like a market where everybody is honest. Both
//! produce an empty answer, full board credit, and a green test suite — so the assertions here are
//! arranged so that **an engine that never links anything cannot pass them**. Each one names a pair
//! the fixture deliberately made the same party and requires the rule to have acted on it.
//!
//! The controls are the other half: a second seller with the same delivered hours from an unrelated
//! buyer must keep every one of them, or the assertions above would also be satisfied by a rule
//! that simply refuses everybody.
//!
//! # Why the digests are written directly
//!
//! The card identity reaches the table through a real checkout against Stripe, which this test
//! cannot run. What it CAN do is state the situation the rule reads — two accounts holding one
//! card — and that is the input under test. The journey from Stripe's charge to this column is
//! `crates/plugins/payments-stripe/tests/instrument_fingerprint.rs` and the live test-mode suite.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_payments_stripe::store;
use sqlx::{PgConnection, PgPool};
use ulid::Ulid;

const ENTITY: &str = "ever-technologies-ltd";

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — this file is the only \
             proof the linkage query links anybody, and an engine that finds nothing is exactly \
             what a silent skip would hide"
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

/// An account, optionally holding a handle — the seller side needs one, the buyer side does not.
async fn account(conn: &mut PgConnection, handle: Option<&str>) -> String {
    let id = Ulid::new().to_string();
    sqlx::query("INSERT INTO account (id, email, handle) VALUES ($1, $2, $3)")
        .bind(&id)
        .bind(format!("{id}@linkage.test"))
        .bind(handle)
        .execute(&mut *conn)
        .await
        .expect("an account");
    id
}

/// Records that this account has paid with this card.
async fn holds_card(conn: &mut PgConnection, account_id: &str, digest: &str) {
    store::remember_instrument(
        conn,
        ENTITY,
        account_id,
        "cus_x",
        &format!("pm_{}", Ulid::new()),
        Some(digest),
    )
    .await
    .expect("remember the instrument");
}

/// **A seller who bought from themselves is found, and a stranger is not.**
///
/// Both halves in one test because either alone is satisfied by a broken engine: one that links
/// everybody passes the first, one that links nobody passes the second.
#[tokio::test]
async fn a_seller_buying_from_themselves_is_linked_and_a_stranger_is_not() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let handle = format!("s{}", Ulid::new().to_string().to_lowercase());
    let seller = account(&mut conn, Some(&handle)).await;
    let alias = account(&mut conn, None).await;
    let stranger = account(&mut conn, None).await;

    // The seller and their second account hold ONE card. Two different `pm_` ids — which is why
    // the payment-method id could never have answered this.
    let card = format!("d{}", Ulid::new());
    holds_card(&mut conn, &seller, &card).await;
    holds_card(&mut conn, &alias, &card).await;
    // The stranger holds a different one. Recorded, not absent: an account with NO card would also
    // fail to match, and then this control would be about missing data rather than about identity.
    holds_card(&mut conn, &stranger, &format!("d{}", Ulid::new())).await;

    let buyers = vec![alias.clone(), stranger.clone()];
    let pairs =
        store::parties_sharing_a_card(&mut conn, ENTITY, std::slice::from_ref(&handle), &buyers)
            .await
            .expect("ask who is who");

    assert!(
        pairs.contains(&(handle.clone(), alias.clone())),
        "the second account holds the seller's own card and must be found — an engine that links \
         nothing passes every other assertion in this file: {pairs:?}"
    );
    assert!(
        !pairs.contains(&(handle.clone(), stranger.clone())),
        "the stranger holds a DIFFERENT card and must not be swept in; a rule that links everybody \
         withholds board credit from sellers who did nothing wrong: {pairs:?}"
    );
    assert_eq!(pairs.len(), 1, "one link, not two and not none: {pairs:?}");
}

/// **An unknown identity links nobody — including another unknown identity.**
///
/// The failure this guards is silent and enormous: every instrument row written before the digest
/// column existed is NULL, and so is every row written by a deployment with no pepper. A join that
/// matched NULL to NULL would report every one of those accounts as a single party and strip board
/// credit from all of them at once.
#[tokio::test]
async fn accounts_with_no_recorded_card_are_not_linked_to_each_other() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let handle = format!("s{}", Ulid::new().to_string().to_lowercase());
    let seller = account(&mut conn, Some(&handle)).await;
    let buyer = account(&mut conn, None).await;

    // Both have an instrument on file and NEITHER has a recorded card identity.
    for holder in [&seller, &buyer] {
        store::remember_instrument(
            &mut conn,
            ENTITY,
            holder,
            "cus_x",
            &format!("pm_{}", Ulid::new()),
            None,
        )
        .await
        .expect("remember an instrument with no card identity");
    }

    assert!(
        store::parties_sharing_a_card(
            &mut conn,
            ENTITY,
            std::slice::from_ref(&handle),
            std::slice::from_ref(&buyer)
        )
        .await
        .expect("ask")
        .is_empty(),
        "two unknowns are not a match — matching them would merge every account whose card was \
         never recorded into one false party"
    );

    // The control: the same two accounts, once their card IS recorded, ARE a match. Without it the
    // emptiness above is also what a query that matches nothing would produce.
    let card = format!("d{}", Ulid::new());
    holds_card(&mut conn, &seller, &card).await;
    holds_card(&mut conn, &buyer, &card).await;
    assert_eq!(
        store::parties_sharing_a_card(
            &mut conn,
            ENTITY,
            std::slice::from_ref(&handle),
            std::slice::from_ref(&buyer)
        )
        .await
        .expect("ask again"),
        vec![(handle, buyer)],
        "once the card is known the pair is found, which is what makes the empty answer above a \
         statement about unknown identities rather than about this query"
    );
}

/// **A card's history belongs to the entity it was used in.**
#[tokio::test]
async fn linkage_does_not_cross_platform_entities() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let handle = format!("s{}", Ulid::new().to_string().to_lowercase());
    let seller = account(&mut conn, Some(&handle)).await;
    let alias = account(&mut conn, None).await;
    let card = format!("d{}", Ulid::new());
    holds_card(&mut conn, &seller, &card).await;
    holds_card(&mut conn, &alias, &card).await;

    assert!(
        store::parties_sharing_a_card(
            &mut conn,
            "some-other-entity",
            std::slice::from_ref(&handle),
            std::slice::from_ref(&alias)
        )
        .await
        .expect("ask in the wrong entity")
        .is_empty(),
        "two deployments' instruments live in one table; a link is a fact about one of them"
    );
    assert!(
        !store::parties_sharing_a_card(
            &mut conn,
            ENTITY,
            std::slice::from_ref(&handle),
            std::slice::from_ref(&alias)
        )
        .await
        .expect("ask in the right one")
        .is_empty(),
        "the control: in the entity it happened in, the same pair IS linked"
    );
}
