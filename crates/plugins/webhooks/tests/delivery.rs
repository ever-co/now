// SPDX-License-Identifier: Apache-2.0
//! The fan-out, held to the property the whole feature turns on.
//!
//! # The row's named control, and why it is one test and not two
//!
//! *"An unsubscribed type is NOT delivered while a subscribed one IS, in the same test."* Two
//! tests could both pass on a fan-out that delivered nothing at all — the first vacuously, the
//! second by being skipped, marked flaky, or quietly deleted. In one test, with one pass over one
//! outbox, the absence is only meaningful because the presence sits beside it.
//!
//! # What else is worth a database
//!
//! The claim. `(endpoint_id, outbox_id)` is unique, and the pass treats a conflict as "somebody
//! else owns this" — so a second pass over the same events must address nothing new. That is the
//! behaviour that makes three worker replicas safe, and it cannot be checked without a real unique
//! index.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_webhooks::MIGRATIONS;
use ever_now_plugin_webhooks::store::{fan_out, list, register};
use sqlx::{PgPool, Row as _};
use ulid::Ulid;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the event filter decides \
             what leaves this product for somebody else's server and must not be skipped silently"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    apply_migrations(
        &pool,
        &MigrationSet {
            schema: "p_webhooks",
            migrations: MIGRATIONS,
        },
    )
    .await
    .expect("webhook migrations");
    Some(pool)
}

/// A committed event, as the outbox holds one.
async fn event(pool: &PgPool, topic: &str, event_type: &str) -> String {
    let id = Ulid::new().to_string();
    // `seq` is gapless WITHIN a topic and assigned explicitly by the writer under the topic's row
    // lock, so a fixture has to assign one too. Each test gets its own topic, which is also what
    // stops two tests racing for the same sequence number.
    sqlx::query(
        "INSERT INTO ever_now_outbox (id, topic, seq, event_type, data)
         VALUES ($1, $2, (SELECT COALESCE(MAX(seq), 0) + 1 FROM ever_now_outbox WHERE topic = $2),
                 $3, '{\"fact\":true}'::jsonb)",
    )
    .bind(&id)
    .bind(topic)
    .bind(event_type)
    .execute(pool)
    .await
    .expect("outbox row");
    id
}

/// One pass at a time.
///
/// `fan_out` is GLOBAL by design — it looks at every live endpoint, because that is what a worker
/// tick does. Production runs it from three replicas at once and the `(endpoint_id, outbox_id)`
/// unique index is what makes that safe; `a_second_pass_addresses_nothing_new` is the test for it.
///
/// But a test that asserts *"my endpoint received exactly my event"* cannot also be racing another
/// pass over the same tables: the two transactions interleave, one commits a delivery outside the
/// other's snapshot, and the failure reads as "the fan-out is broken" when what happened is that
/// two tests ran at once. Every one of these took a turn at failing that way before this lock, and
/// every one passed serially — which is the tell.
///
/// So the file serialises itself rather than the suite being told to run single-threaded: the
/// constraint belongs to these six tests, not to whoever runs them. An ASYNC mutex, because the
/// guard is held across every await in the test — a std one held over an await is a deadlock
/// waiting for the runtime to reuse the thread, and clippy refuses it for exactly that reason.
static ONE_PASS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A batch no sibling test can exhaust.
///
/// The limit is real production behaviour — a pass drains in chunks — and these files run in
/// parallel against one database, so a hundred is a number another test's events can fill before
/// this one's event is reached. Asking for a chunk big enough is what makes the assertion about
/// the fan-out rather than about how busy the database was.
const BATCH: i64 = 100_000;

/// Which outbox rows this endpoint was addressed.
async fn addressed(pool: &PgPool, endpoint_id: &str) -> Vec<String> {
    sqlx::query("SELECT outbox_id FROM p_webhooks.delivery WHERE endpoint_id = $1")
        .bind(endpoint_id)
        .fetch_all(pool)
        .await
        .expect("deliveries")
        .into_iter()
        .map(|row| row.try_get::<String, _>("outbox_id").expect("outbox_id"))
        .collect()
}

#[tokio::test]
async fn a_subscribed_type_is_delivered_and_an_unsubscribed_one_is_not() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let account = Ulid::new().to_string();
    // The account's OWN topic, and both halves of that matter. Owned, because the fan-out only
    // addresses an endpoint events on topics its account owns — a bare ULID topic belongs to
    // nobody and every assertion below would be about the tenancy boundary instead of about the
    // property the test names. Per test, because `seq` is gapless within a topic, so two tests
    // sharing one would race for the same sequence number and fail on the unique index.
    let topic = format!("account/{account}");
    let mut conn = pool.acquire().await.expect("connection");

    let endpoint = register(
        &mut conn,
        &account,
        "https://hooks.example.test/ever_now",
        &["slot.sold".to_owned()],
    )
    .await
    .expect("register");

    let wanted = event(&pool, &topic, "slot.sold").await;
    let unwanted = event(&pool, &topic, "rank.claimed").await;

    fan_out(&mut conn, BATCH).await.expect("fan out");

    // Asserted on THIS endpoint's own deliveries, never on the report's counters: `fan_out` is
    // global by design and these tests run in parallel against one database, so a sibling test
    // legitimately consumes rows this one created. What is this test's own is the pair of events
    // it wrote and the endpoint it registered.
    let got = addressed(&pool, &endpoint.endpoint.id).await;
    assert!(!got.is_empty(), "the endpoint was addressed nothing at all");

    // THE PAIR. Either half alone passes on a fan-out that delivers nothing.
    assert!(
        got.contains(&wanted),
        "a subscribed type was not delivered — the filter refuses everything"
    );
    assert!(
        !got.contains(&unwanted),
        "an unsubscribed type was delivered to an endpoint that did not ask for it"
    );
}

#[tokio::test]
async fn an_empty_filter_means_every_type_rather_than_none() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let account = Ulid::new().to_string();
    // The account's OWN topic, and both halves of that matter. Owned, because the fan-out only
    // addresses an endpoint events on topics its account owns — a bare ULID topic belongs to
    // nobody and every assertion below would be about the tenancy boundary instead of about the
    // property the test names. Per test, because `seq` is gapless within a topic, so two tests
    // sharing one would race for the same sequence number and fail on the unique index.
    let topic = format!("account/{account}");
    let mut conn = pool.acquire().await.expect("connection");

    let open = register(&mut conn, &account, "https://hooks.example.test/all", &[])
        .await
        .expect("register");

    let one = event(&pool, &topic, "slot.sold").await;
    let two = event(&pool, &topic, "rank.claimed").await;
    fan_out(&mut conn, BATCH).await.expect("fan out");

    let got = addressed(&pool, &open.endpoint.id).await;
    assert!(
        got.contains(&one) && got.contains(&two),
        "an unfiltered endpoint missed an event"
    );

    // THE CONTROL: a filtered endpoint registered in the same breath still filters, so "empty
    // means all" is a decision about the empty case and not the filter being ignored.
    let narrow = register(
        &mut conn,
        &account,
        "https://hooks.example.test/narrow",
        &["slot.sold".to_owned()],
    )
    .await
    .expect("register");
    fan_out(&mut conn, BATCH).await.expect("fan out");
    let narrow_got = addressed(&pool, &narrow.endpoint.id).await;
    assert!(
        !narrow_got.contains(&two),
        "the filter stopped being applied"
    );
}

#[tokio::test]
async fn a_second_pass_addresses_nothing_new() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let account = Ulid::new().to_string();
    // The account's OWN topic, and both halves of that matter. Owned, because the fan-out only
    // addresses an endpoint events on topics its account owns — a bare ULID topic belongs to
    // nobody and every assertion below would be about the tenancy boundary instead of about the
    // property the test names. Per test, because `seq` is gapless within a topic, so two tests
    // sharing one would race for the same sequence number and fail on the unique index.
    let topic = format!("account/{account}");
    let mut conn = pool.acquire().await.expect("connection");
    let endpoint = register(&mut conn, &account, "https://hooks.example.test/once", &[])
        .await
        .expect("register");
    let mine = event(&pool, &topic, "slot.sold").await;

    fan_out(&mut conn, BATCH).await.expect("first pass");
    fan_out(&mut conn, BATCH).await.expect("second pass");

    // The property is that ONE outbox row produces ONE delivery for this endpoint, however many
    // passes run over it. Not that the delivery COUNT stands still — these tests run in parallel
    // against one database and this endpoint subscribes to everything, so a sibling test writing
    // its own event legitimately adds a row here and a count assertion would call that a
    // duplicate. Counting THIS event is the assertion; the rest is other tests doing their job.
    let got = addressed(&pool, &endpoint.endpoint.id).await;
    let mine_count = got.iter().filter(|id| *id == &mine).count();
    assert_eq!(
        mine_count, 1,
        "one event produced {mine_count} deliveries for one endpoint after two passes"
    );

    // THE CONTROL: it was delivered at all. `== 1` is also what a count of zero is not, but a
    // reader should not have to derive that, and a fan-out that addressed nothing would
    // otherwise fail here with a message about duplication.
    assert!(
        got.contains(&mine),
        "the endpoint never received the event this test wrote"
    );
}

/// An event's id is minted when it is written, so one written first can commit last. The endpoint
/// has then already been addressed the newer one, and still gets the older.
#[tokio::test]
async fn an_event_that_commits_after_a_newer_one_is_delivered_once() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let account = Ulid::new().to_string();
    let mut conn = pool.acquire().await.expect("connection");
    let before = event(&pool, &format!("account/{account}"), "slot.sold").await;
    let endpoint = register(&mut conn, &account, "https://hooks.example.test/late", &[])
        .await
        .expect("register")
        .endpoint
        .id;

    // Two topics of one account: inside a topic the writer's row lock keeps the order.
    let slow_id = Ulid::new().to_string();
    let mut slow = pool.begin().await.expect("a transaction");
    sqlx::query(
        "INSERT INTO ever_now_outbox (id, topic, seq, event_type, data)
         VALUES ($1, $2, 1, 'money.refund_started', '{}'::jsonb)",
    )
    .bind(&slow_id)
    .bind(format!("money/{account}"))
    .execute(&mut *slow)
    .await
    .expect("the first event, not committed yet");
    // An id minted in the same millisecond would sort by chance.
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let quick = event(&pool, &format!("account/{account}"), "slot.sold").await;
    assert!(slow_id < quick);

    fan_out(&mut conn, BATCH).await.expect("the first pass");
    assert_eq!(
        addressed(&pool, &endpoint).await,
        std::slice::from_ref(&quick)
    );

    slow.commit().await.expect("the first event commits");
    for _ in 0..2 {
        fan_out(&mut conn, BATCH).await.expect("a later pass");
        let mut got = addressed(&pool, &endpoint).await;
        got.sort();
        assert_eq!(got, [slow_id.clone(), quick.clone()]);
        assert!(!got.contains(&before), "history from before it registered");
    }
}

#[tokio::test]
async fn a_disabled_endpoint_is_skipped_and_a_live_one_beside_it_is_not() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let account = Ulid::new().to_string();
    // The account's OWN topic, and both halves of that matter. Owned, because the fan-out only
    // addresses an endpoint events on topics its account owns — a bare ULID topic belongs to
    // nobody and every assertion below would be about the tenancy boundary instead of about the
    // property the test names. Per test, because `seq` is gapless within a topic, so two tests
    // sharing one would race for the same sequence number and fail on the unique index.
    let topic = format!("account/{account}");
    let mut conn = pool.acquire().await.expect("connection");

    let dead = register(&mut conn, &account, "https://hooks.example.test/dead", &[])
        .await
        .expect("register");
    let live = register(&mut conn, &account, "https://hooks.example.test/live", &[])
        .await
        .expect("register");

    // Disabled BEFORE the event exists. The order is the test: these files run in parallel against
    // one database, so an endpoint left live for even one sibling's pass is legitimately addressed
    // — and the assertion below would then be about scheduling rather than about being disabled.
    sqlx::query("UPDATE p_webhooks.endpoint SET disabled_at = now() WHERE id = $1")
        .bind(&dead.endpoint.id)
        .execute(&pool)
        .await
        .expect("disable");

    let mine = event(&pool, &topic, "slot.sold").await;
    fan_out(&mut conn, BATCH).await.expect("fan out");

    assert!(
        !addressed(&pool, &dead.endpoint.id).await.contains(&mine),
        "a disabled endpoint was addressed an event written after it was disabled"
    );
    // THE CONTROL, one column apart: the endpoint registered in the same breath, still live, got
    // it. Without this the assertion above passes on a fan-out that addressed nobody.
    assert!(
        addressed(&pool, &live.endpoint.id).await.contains(&mine),
        "the live endpoint beside it was not addressed either — the skip is not about disabling"
    );

    // A disabled endpoint is kept, not deleted: the operator has to be able to see why their
    // integration stopped.
    let listed = list(&mut conn, &account).await.expect("list");
    assert!(
        listed
            .iter()
            .any(|e| e.id == dead.endpoint.id && e.disabled_at.is_some()),
        "a disabled endpoint vanished from the operator's own list"
    );
}

#[tokio::test]
async fn a_secret_is_returned_once_and_never_listed() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let account = Ulid::new().to_string();
    let mut conn = pool.acquire().await.expect("connection");

    let made = register(
        &mut conn,
        &account,
        "https://hooks.example.test/secret",
        &[],
    )
    .await
    .expect("register");
    assert!(
        made.secret.starts_with("whsec_"),
        "no signing secret was minted"
    );

    // `Endpoint` has no secret FIELD, so this is a serialisation check rather than a filter check:
    // the shape a route would hand back cannot carry the key even if somebody wanted it to.
    let listed = list(&mut conn, &account).await.expect("list");
    let json = serde_json::to_string(&listed).expect("serialise");
    assert!(
        !json.contains(&made.secret),
        "a signing secret reached the operator's endpoint list"
    );
    assert!(
        !json.contains("whsec_"),
        "a signing secret shape reached the list: {json}"
    );

    // THE CONTROL: the endpoint IS in that list, so the absence above is about the secret.
    assert!(
        json.contains(&made.endpoint.id),
        "the endpoint itself is missing: {json}"
    );
}

#[tokio::test]
async fn an_http_endpoint_is_refused_with_a_sentence() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let account = Ulid::new().to_string();
    let mut conn = pool.acquire().await.expect("connection");

    // A signed payload over http is a signed payload in the clear.
    assert!(
        register(&mut conn, &account, "http://hooks.example.test/x", &[])
            .await
            .is_err()
    );
    assert!(
        register(&mut conn, &account, "/relative", &[])
            .await
            .is_err()
    );

    // THE CONTROL: https registers, so the refusals are about the scheme.
    assert!(
        register(&mut conn, &account, "https://hooks.example.test/ok", &[])
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn an_endpoint_is_addressed_its_own_accounts_events_and_not_another_accounts() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let mine = Ulid::new().to_string();
    let theirs = Ulid::new().to_string();
    let mut conn = pool.acquire().await.expect("connection");

    // Two accounts, two markets, one webhook. A fan-out that reads every live endpoint and every
    // committed row and joins them on nothing gets this wrong: ONE registration would deliver
    // every other seller's bids, sales and refunds to an address its owner chose.
    let endpoint = register(&mut conn, &mine, "https://hooks.example.test/mine", &[])
        .await
        .expect("register");

    let ours = event(&pool, &format!("account/{mine}"), "slot.sold").await;
    let not_ours = event(&pool, &format!("account/{theirs}"), "slot.sold").await;
    // A public aggregate belongs to nobody, and "nobody" must not resolve to "everybody".
    let public = event(&pool, &format!("tag:{}", Ulid::new()), "rank.claimed").await;

    fan_out(&mut conn, BATCH).await.expect("fan out");

    let got = addressed(&pool, &endpoint.endpoint.id).await;

    // THE PAIR, in one test for the same reason the type filter is: an isolation assertion alone
    // passes perfectly on a fan-out that delivers nothing to anybody, and that is precisely what a
    // scoping bug in the other direction looks like.
    assert!(
        got.contains(&ours),
        "the endpoint was not addressed its own account's event — the scoping refuses everything"
    );
    assert!(
        !got.contains(&not_ours),
        "another account's event was delivered to this operator's endpoint"
    );
    assert!(
        !got.contains(&public),
        "a public aggregate topic was delivered as though it belonged to this account"
    );

    // The same boundary from the other side: the SAME event is deliverable when the account owns
    // the topic, so the refusal above is about ownership and not about the event being unroutable.
    let neighbour = register(&mut conn, &theirs, "https://hooks.example.test/theirs", &[])
        .await
        .expect("register");
    let after = event(&pool, &format!("account/{theirs}"), "slot.sold").await;
    fan_out(&mut conn, BATCH).await.expect("fan out");
    assert!(
        addressed(&pool, &neighbour.endpoint.id)
            .await
            .contains(&after),
        "the other account's own endpoint was not addressed its own event either"
    );
}

#[tokio::test]
async fn a_loopback_endpoint_registers_so_a_receiver_can_be_run_locally() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let account = Ulid::new().to_string();
    let mut conn = pool.acquire().await.expect("connection");

    // The exception `apps/web/e2e/webhooks.spec.ts` runs on, and the only way an integrator sees a
    // real signed delivery before pointing this at production.
    assert!(
        register(&mut conn, &account, "http://127.0.0.1:8899/hook", &[])
            .await
            .is_ok(),
        "loopback http was refused, so no receiver can be run locally"
    );
    // THE CONTROL, one character apart: a host that merely begins with the loopback address is
    // somebody else's machine, and a prefix test would have passed the line above and this one.
    assert!(
        register(&mut conn, &account, "http://127.0.0.1.evil.test/hook", &[])
            .await
            .is_err(),
        "a host that only starts with 127.0.0.1 was treated as loopback"
    );
}
