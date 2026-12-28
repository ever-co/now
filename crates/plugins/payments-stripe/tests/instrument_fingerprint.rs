// SPDX-License-Identifier: Apache-2.0
//! The card behind a saved instrument, and what the store does with it.
//!
//! Spec 019 FR-040 allows exactly three grounds for deciding two accounts are one party, and the
//! first is a *shared payment instrument*. A `pm_…` id cannot evaluate it: that id is
//! PER-CUSTOMER — the same physical card saved by two accounts is two ids. A linkage rule keyed on
//! it does not merely under-report, it reports the wrong thing confidently: it answers "two
//! strangers" for the one case it exists to catch.
//!
//! So the store records the card itself in a column of its own, and these tests are about the two
//! ways a column like it goes wrong.
//!
//! The first is ERASURE. An instrument is remembered on every charge it makes, and the fingerprint
//! is not always in hand; a write that took the newest value would let a later, blinder
//! observation overwrite the evidence an earlier one established.
//!
//! The second is UNKNOWN READ AS DISTINCT. Every row written before this column existed is NULL. A
//! linkage query that treats "no fingerprint recorded" as "a different card" grants board credit
//! for missing data — which is not a conservative failure, it is the silent pass the whole defence
//! exists to prevent. Each test here therefore carries its control: an absence is asserted beside a
//! case that would have produced a presence.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_payments_stripe::{MIGRATIONS, SCHEMA, store};
use sqlx::{PgConnection, PgPool, Row as _};

const ENTITY: &str = "ever-technologies-ltd";

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — this file is the only \
             proof that a card's identity survives being written, and a silent skip is how the \
             column came to be missing in the first place"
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
    .expect("the Stripe plugin's own schema");
    Some(pool)
}

/// An account to hang instruments off.
///
/// `p_payments_stripe.instrument` references `account(id)` — D71's named exception, and the reason
/// a row here is always a movement somebody owns.
async fn account(conn: &mut PgConnection) -> String {
    let id = ulid::Ulid::new().to_string();
    sqlx::query("INSERT INTO account (id, email) VALUES ($1, $2)")
        .bind(&id)
        .bind(format!("{id}@instrument.test"))
        .execute(&mut *conn)
        .await
        .expect("an account to own the instrument");
    id
}

fn method() -> String {
    format!("pm_{}", ulid::Ulid::new())
}

async fn fingerprint_of(conn: &mut PgConnection, payment_method: &str) -> Option<String> {
    sqlx::query(
        "SELECT instrument_digest FROM p_payments_stripe.instrument
          WHERE entity = $1 AND payment_method = $2",
    )
    .bind(ENTITY)
    .bind(payment_method)
    .fetch_one(&mut *conn)
    .await
    .expect("the instrument row this test just wrote")
    .get::<Option<String>, _>(0)
}

/// The value the rail read off the charge is the value the next reader gets.
///
/// The control is the second instrument: written the same way, through the same function, on the
/// same connection, with `None` — and it reads back NULL. Without it, "the column says `fp_alpha`"
/// is also what a column defaulted to `fp_alpha` would say.
#[tokio::test]
async fn a_fingerprint_round_trips_and_a_blank_one_stays_blank() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let account = account(&mut conn).await;
    let known = method();
    let blank = method();

    store::remember_instrument(
        &mut conn,
        ENTITY,
        &account,
        "cus_x",
        &known,
        Some("fp_alpha"),
    )
    .await
    .expect("remember an instrument whose card the rail named");
    store::remember_instrument(&mut conn, ENTITY, &account, "cus_x", &blank, None)
        .await
        .expect("remember an instrument whose card the rail did not name");

    assert_eq!(
        fingerprint_of(&mut conn, &known).await.as_deref(),
        Some("fp_alpha"),
        "the identity the rail reported must be the identity a later reader finds"
    );
    assert_eq!(
        fingerprint_of(&mut conn, &blank).await,
        None,
        "the control: an unnamed card stays unnamed, so the assertion above is about the VALUE \
         written and not about the column having one"
    );
}

/// A blinder later write must not erase what an earlier one learned, and an earlier blank must not
/// be permanent.
///
/// These are two halves of one rule and they have to be asserted together: `DO NOTHING` passes the
/// first half and fails the second, and "last write wins" passes the second and fails the first.
#[tokio::test]
async fn a_later_write_fills_a_blank_and_never_erases_a_value() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let account = account(&mut conn).await;
    let learned_late = method();
    let learned_early = method();

    // Learned late: the first charge did not carry the card, the second did.
    store::remember_instrument(&mut conn, ENTITY, &account, "cus_x", &learned_late, None)
        .await
        .expect("first observation, blind");
    store::remember_instrument(
        &mut conn,
        ENTITY,
        &account,
        "cus_x",
        &learned_late,
        Some("fp_beta"),
    )
    .await
    .expect("second observation, with the card");
    assert_eq!(
        fingerprint_of(&mut conn, &learned_late).await.as_deref(),
        Some("fp_beta"),
        "a blank must be fillable — `DO NOTHING` would pin this row at the first, blind write and \
         the card would stay unknown for the life of the instrument"
    );

    // Learned early: now the SECOND charge is the blind one, and it must change nothing.
    store::remember_instrument(
        &mut conn,
        ENTITY,
        &account,
        "cus_x",
        &learned_early,
        Some("fp_gamma"),
    )
    .await
    .expect("first observation, with the card");
    store::remember_instrument(&mut conn, ENTITY, &account, "cus_x", &learned_early, None)
        .await
        .expect("second observation, blind");
    assert_eq!(
        fingerprint_of(&mut conn, &learned_early).await.as_deref(),
        Some("fp_gamma"),
        "a blind write must not erase evidence: the next charge on a saved card routinely arrives \
         without expanded details, and losing the identity there would quietly disarm the check"
    );

    // And a CHANGED identity is a contradiction, not a correction.
    store::remember_instrument(
        &mut conn,
        ENTITY,
        &account,
        "cus_x",
        &learned_early,
        Some("fp_delta"),
    )
    .await
    .expect("a third observation, disagreeing with the first");
    assert_eq!(
        fingerprint_of(&mut conn, &learned_early).await.as_deref(),
        Some("fp_gamma"),
        "one payment method cannot be two cards; taking the newer value would let a later charge \
         rewrite what an earlier one established, which is the erasure this rule forbids"
    );
}

/// The question FR-040 asks: who else has paid with this card?
///
/// Three accounts, and the answer must separate them — two that share a card, one that has its
/// own. Both halves matter: a query that returned everyone would also return the pair, and one
/// that returned nobody would also be consistent with "they are strangers".
#[tokio::test]
async fn two_accounts_on_one_card_are_found_and_a_third_is_not() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let one = account(&mut conn).await;
    let two = account(&mut conn).await;
    let other = account(&mut conn).await;
    let shared = format!("fp_shared_{}", ulid::Ulid::new());
    let alone = format!("fp_alone_{}", ulid::Ulid::new());

    // The same card saved by two accounts: two DIFFERENT `pm_` ids, which is exactly why the
    // `pm_` id could never have answered this question.
    for holder in [&one, &two] {
        store::remember_instrument(&mut conn, ENTITY, holder, "cus_x", &method(), Some(&shared))
            .await
            .expect("remember a shared card");
    }
    store::remember_instrument(&mut conn, ENTITY, &other, "cus_x", &method(), Some(&alone))
        .await
        .expect("remember an unrelated card");

    let mut found = store::accounts_sharing_card(&mut conn, ENTITY, &shared)
        .await
        .expect("ask who shares the card");
    found.sort();
    let mut expected = vec![one.clone(), two.clone()];
    expected.sort();
    assert_eq!(
        found, expected,
        "both accounts paid with the one card, and both must be in the answer"
    );
    assert!(
        !found.contains(&other),
        "the control: an account on a DIFFERENT card is not in the answer, so the assertion above \
         is about matching and not about the query returning every row it can see"
    );

    // An entity it never happened in answers nothing. The entity is not decoration: two
    // deployments' instruments live in one table.
    assert!(
        store::accounts_sharing_card(&mut conn, "some-other-entity", &shared)
            .await
            .expect("ask in the wrong entity")
            .is_empty(),
        "a card's history belongs to the entity it was used in"
    );
}

/// Rows with no fingerprint must never group together.
///
/// This is the failure that would be invisible. Every row written before the column existed is
/// NULL, so a query matching NULL to NULL would find one vast party of every historic instrument
/// and report them as the same person. The assertion is that unknown accounts are NOT returned —
/// with a control proving the same accounts ARE findable once their card is known, so "empty"
/// cannot be the query simply failing to see them.
#[tokio::test]
async fn unknown_identities_never_match_each_other() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let one = account(&mut conn).await;
    let two = account(&mut conn).await;
    let method_one = method();
    let method_two = method();

    for (holder, pm) in [(&one, &method_one), (&two, &method_two)] {
        store::remember_instrument(&mut conn, ENTITY, holder, "cus_x", pm, None)
            .await
            .expect("remember an instrument whose card is unknown");
    }

    // There is no fingerprint to ask about, which is the point: the signature refuses to carry the
    // absence into the query at all. The nearest thing a careless caller could do is ask with an
    // empty string, and that must find nothing rather than everything.
    assert!(
        store::accounts_sharing_card(&mut conn, ENTITY, "")
            .await
            .expect("ask with an empty identity")
            .is_empty(),
        "an empty identity is not an identity; matching it to the NULL rows would merge every \
         account whose card was never recorded into one false party"
    );

    // The control: the very same accounts become findable the moment their card IS named, so the
    // emptiness above is a statement about unknown identities and not about these accounts being
    // invisible to this query.
    let shared = format!("fp_late_{}", ulid::Ulid::new());
    for (holder, pm) in [(&one, &method_one), (&two, &method_two)] {
        store::remember_instrument(&mut conn, ENTITY, holder, "cus_x", pm, Some(&shared))
            .await
            .expect("the card is learned on a later charge");
    }
    let mut found = store::accounts_sharing_card(&mut conn, ENTITY, &shared)
        .await
        .expect("ask again, now that the card is known");
    found.sort();
    let mut expected = vec![one, two];
    expected.sort();
    assert_eq!(
        found, expected,
        "once the identity is known the pair is found — which is what makes the empty answer \
         above a statement about unknown identities rather than about this query"
    );
}

/// **The database refuses a raw provider identifier, whatever the code does.**
///
/// FR-043's requirement is that the value is not KEPT, and every other guarantee here is a
/// property of code that can be edited. This one is a constraint: the column the first build of
/// this feature wrote Stripe's own fingerprint into may now hold nothing but NULL, so a future
/// write of one fails at the database rather than passing review.
///
/// The control is the second insert. Without it, "the write failed" is also what a broken table, a
/// missing schema or a bad column name produces — so the same row, differing only in which column
/// carries the value, must succeed.
#[tokio::test]
async fn the_raw_fingerprint_column_can_never_be_filled_again() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let account = account(&mut conn).await;

    let refused = sqlx::query(
        "INSERT INTO p_payments_stripe.instrument
             (entity, account_id, payment_method, customer, fingerprint)
         VALUES ($1, $2, $3, 'cus_x', 'fp_stripes_own_identifier')",
    )
    .bind(ENTITY)
    .bind(&account)
    .bind(method())
    .execute(&mut *conn)
    .await;
    let error = refused.expect_err(
        "writing a reusable provider identifier must be impossible, not merely discouraged",
    );
    assert!(
        error
            .to_string()
            .contains("instrument_fingerprint_never_stored"),
        "the refusal must come from the constraint that means it, so a reader of the failure \
         learns the rule rather than guessing at a type error: got `{error}`"
    );

    // The control: the SAME row, with the identity in the column that is allowed to hold one.
    store::remember_instrument(
        &mut conn,
        ENTITY,
        &account,
        "cus_x",
        &method(),
        Some("a1b2c3"),
    )
    .await
    .expect("a digest is what this table is for, so this must succeed");
}
