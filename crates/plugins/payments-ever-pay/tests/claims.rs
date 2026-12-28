// SPDX-License-Identifier: Apache-2.0
//! The rail's own bookkeeping against a real Postgres.
//!
//! Runs when `DATABASE_URL` names a database (a throwaway one: it applies the core and this
//! plugin's migrations); skips with a notice when it is unset. Once a database is named, every
//! failure is a failure.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::atomic::{AtomicU64, Ordering};

use ever_now_db::{PgPool, apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_payments_ever_pay::store::{self, MovementRow, RefundClaim};
use ever_now_plugin_payments_ever_pay::{MIGRATIONS, SCHEMA};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn unique(label: &str) -> String {
    format!(
        "{label}-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        eprintln!("SKIP claims: DATABASE_URL is unset");
        return None;
    };
    let pool = connect(&url, 8)
        .await
        .expect("DATABASE_URL is set but unreachable");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations apply");
    let set = MigrationSet {
        schema: SCHEMA,
        migrations: MIGRATIONS,
    };
    apply_migrations(&pool, &set)
        .await
        .expect("the plugin's migrations apply");
    Some(pool)
}

async fn a_flow(pool: &PgPool, amount_minor: i64) -> String {
    let id = format!("flow_{}", unique("t"));
    let mut conn = pool.acquire().await.expect("connection");
    store::insert_movement(
        &mut conn,
        &MovementRow {
            id: id.clone(),
            kind: "flow".to_owned(),
            entity: "test".to_owned(),
            idempotency_key: unique("cap"),
            payer_account: "acct".to_owned(),
            payer_party: "pyr_test".to_owned(),
            payee_party: Some("pye_test".to_owned()),
            amount_minor,
            currency: "usd".to_owned(),
            reservation: None,
            slot_id: None,
            hold_id: None,
            status: "open".to_owned(),
        },
    )
    .await
    .expect("a flow movement");
    id
}

/// Two refunds of one flow under DIFFERENT keys, racing: each alone fits what the sale charged,
/// together they do not. Exactly one is claimed; the other is refused with the first one's total.
#[tokio::test]
async fn concurrent_refunds_of_one_flow_never_claim_more_than_the_sale_charged() {
    let Some(pool) = pool().await else { return };
    for _ in 0..10 {
        let flow = a_flow(&pool, 1_000).await;
        let (first, second) = (unique("rf"), unique("rf"));
        let claim = |key: String| {
            let (pool, flow) = (pool.clone(), flow.clone());
            async move {
                let mut conn = pool.acquire().await.expect("connection");
                store::claim_refund(&mut conn, &flow, &key, 600, 1_000)
                    .await
                    .expect("a claim")
            }
        };
        let (a, b) = tokio::join!(claim(first.clone()), claim(second.clone()));
        let held = [a, b]
            .iter()
            .filter(|c| matches!(c, RefundClaim::Held { .. }))
            .count();
        assert_eq!(
            held, 1,
            "exactly one of two over-the-total refunds: {a:?} {b:?}"
        );
        assert!(
            [a, b].contains(&RefundClaim::Exceeds { claimed: 600 }),
            "{a:?} {b:?}"
        );

        // A retry of the claimed key keeps its claim and sees no one else's.
        let winner = if matches!(a, RefundClaim::Held { .. }) {
            first
        } else {
            second
        };
        let mut conn = pool.acquire().await.expect("connection");
        assert_eq!(
            store::claim_refund(&mut conn, &flow, &winner, 600, 1_000)
                .await
                .expect("a replay"),
            RefundClaim::Held { others: 0 }
        );
        // The rest of the sale is still there to refund, under a third key.
        assert_eq!(
            store::claim_refund(&mut conn, &flow, &unique("rf"), 400, 1_000)
                .await
                .expect("the rest"),
            RefundClaim::Held { others: 600 }
        );
        // A claim refused for good is given back, so it blocks nothing later.
        store::release_refund_claim(&mut conn, &winner)
            .await
            .expect("release");
        assert_eq!(
            store::claim_refund(&mut conn, &flow, &unique("rf"), 600, 1_000)
                .await
                .expect("after the release"),
            RefundClaim::Held { others: 400 }
        );
    }
}

/// A retry that finds no flow at Ever Pay re-decides the opening, and the new body is stored before
/// it goes out: under the same key while the first send may still be running, as a new attempt
/// (`<key>#<attempt>`) once it cannot be. A flow once recorded is never re-decided.
#[tokio::test]
async fn a_redecided_opening_is_a_new_attempt_under_its_own_key() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let key = unique("cap");
    let first = serde_json::json!({ "rate": { "amount": "0.0100" } });
    let row = store::decide_opening(&mut conn, &key, "slot_1", &first)
        .await
        .expect("decide");
    assert_eq!((row.attempt, row.pay_key()), (0, key.clone()));

    let since = row.created_at;

    // Re-priced while the first send may still be running: the same key, its age kept.
    let later = serde_json::json!({ "rate": { "amount": "0.0125" } });
    let row = store::redecide_opening(&mut conn, &key, &later, false)
        .await
        .expect("re-decide under the same key");
    assert_eq!((row.attempt, row.pay_key()), (0, key.clone()));
    assert_eq!(
        row.request, later,
        "the new body is stored before it is sent"
    );
    assert_eq!(
        row.created_at, since,
        "the key's age is when it was FIRST used"
    );
    // A send is recorded on the row; a same-key re-decision keeps it (the window for a
    // new key runs from the last send that may have run, not from the key's first use).
    let sent = since + time::Duration::seconds(7);
    store::set_last_sent(&mut conn, &key, Some(sent))
        .await
        .expect("a send");
    let again = serde_json::json!({ "rate": { "amount": "0.0130" } });
    let row = store::redecide_opening(&mut conn, &key, &again, false)
        .await
        .expect("re-decide under the same key");
    assert_eq!(
        row.last_sent_at,
        Some(sent),
        "a same-key re-decision keeps the last send"
    );

    // Re-priced once nothing under the key can be running: a new attempt under its own key.
    let latest = serde_json::json!({ "rate": { "amount": "0.0150" } });
    let row = store::redecide_opening(&mut conn, &key, &latest, true)
        .await
        .expect("re-decide under a new key");
    assert_eq!(row.attempt, 1);
    assert_eq!(row.pay_key(), format!("{key}#1"));
    assert_eq!(
        row.last_sent_at, None,
        "nothing has been sent under the new key yet"
    );
    assert_eq!(row.request, latest);
    assert!(row.created_at >= since, "the new key's age starts now");

    // Once a flow is recorded, the opening is settled: a late re-decision changes nothing.
    store::opened(&mut conn, &key, "flow_x")
        .await
        .expect("opened");
    let row = store::redecide_opening(&mut conn, &key, &first, true)
        .await
        .expect("no-op");
    assert_eq!((row.attempt, row.request), (1, latest));
    assert_eq!(row.flow_id.as_deref(), Some("flow_x"));
}

/// Putting a send time back is compare-and-set — a send recorded after mine
/// is never undone.
#[tokio::test]
async fn restoring_a_send_time_never_undoes_a_later_send() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let key = unique("cap");
    store::decide_opening(&mut conn, &key, "slot_cas", &serde_json::json!({ "n": 1 }))
        .await
        .expect("decide");
    let mine = store::mark_sent(&mut conn, &key)
        .await
        .expect("mark")
        .expect("a send time");
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    let later = store::mark_sent(&mut conn, &key)
        .await
        .expect("mark")
        .expect("a later send time");
    assert!(later > mine);
    let restored = store::restore_last_sent(&mut conn, &key, mine, None)
        .await
        .expect("restore");
    assert!(!restored, "a later send was undone");
    let row = store::opening(&mut conn, &key)
        .await
        .expect("read")
        .expect("row");
    assert_eq!(row.last_sent_at, Some(later));
    // My own send, still the latest: put back.
    assert!(
        store::restore_last_sent(&mut conn, &key, later, Some(mine))
            .await
            .expect("restore")
    );
    let row = store::opening(&mut conn, &key)
        .await
        .expect("read")
        .expect("row");
    assert_eq!(row.last_sent_at, Some(mine));
}

/// The age of the last send is measured by the database's clock — the one
/// that stamped it — so the key-switch window cannot drift by however far the worker's clock is.
///
/// What this pins is that the age comes from the query (`now() - last_sent_at`). It cannot fail
/// on the regression it guards against — the age taken from the WORKER's clock — because the test
/// and its database share one host clock: that needs a database whose clock is skewed from the
/// worker's, which a test cannot arrange.
#[tokio::test]
async fn the_age_of_the_last_send_is_the_databases() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let key = unique("cap");
    store::decide_opening(&mut conn, &key, "slot_age", &serde_json::json!({ "n": 1 }))
        .await
        .expect("decide");
    let row = store::opening(&mut conn, &key)
        .await
        .expect("read")
        .expect("row");
    assert_eq!(row.since_sent, None, "never sent: no age");
    sqlx::query(
        "UPDATE p_payments_ever_pay.opening SET last_sent_at = now() - interval '7 minutes'
          WHERE idempotency_key = $1",
    )
    .bind(&key)
    .execute(&mut *conn)
    .await
    .expect("aged by the database's clock");
    let age = store::opening(&mut conn, &key)
        .await
        .expect("read")
        .expect("row")
        .since_sent
        .expect("an age");
    assert!(
        (age - time::Duration::minutes(7)).abs() < time::Duration::seconds(5),
        "{age}"
    );
}
