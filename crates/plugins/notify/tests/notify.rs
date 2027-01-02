// SPDX-License-Identifier: Apache-2.0
//! The fan-out against real Postgres: told exactly once, and only people who exist.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_notify::{MIGRATIONS, notify_pass};
use sqlx::{PgConnection, PgPool, Row};
use ulid::Ulid;

/// The hour the relay tests' booking is for.
const BLOCK: (time::OffsetDateTime, time::OffsetDateTime) = (
    time::macros::datetime!(2026-09-01 15:00 UTC),
    time::macros::datetime!(2026-09-01 16:00 UTC),
);

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the notification lane is a product surface"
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
            schema: "p_notify",
            migrations: MIGRATIONS,
        },
    )
    .await
    .expect("notify migrations");
    Some(pool)
}

fn unique(label: &str) -> String {
    // A clock alone is not unique. Tests in one binary run CONCURRENTLY, so two calls can read
    // the same nanosecond — and then two ids a test believes are distinct are one id, the second
    // insert fails on a key it believed was fresh, and the failure reads as a product defect.
    //
    // 🔴 The counter is a SEPARATE FIELD, not added to the clock. Adding it looked right and is
    // not: a sum is one number two different pairs can reach — a call at tick T with counter 5
    // and a call at tick T+2 with counter 3 render the same string. A concurrency test meets it
    // only by chance (2 in 2000), so it can pass a test written to prove it cannot happen.
    //
    // Rendered side by side the pair is injective, because the counter alone already is: every
    // caller gets its own value from one atomic. The clock is what keeps ids fresh across RUNS;
    // the counter is what keeps them distinct within one.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{label}-{nanos}-{seq}")
}

async fn insert_account(conn: &mut PgConnection, email: &str, handle: Option<&str>) -> String {
    let id = Ulid::new().to_string();
    sqlx::query("INSERT INTO account (id, email, handle) VALUES ($1, $2, $3)")
        .bind(&id)
        .bind(email)
        .bind(handle)
        .execute(&mut *conn)
        .await
        .expect("account insert");
    id
}

async fn insert_event(
    conn: &mut PgConnection,
    event_type: &str,
    data: serde_json::Value,
) -> String {
    let id = Ulid::new().to_string();
    // A private per-test topic keeps seq trivially unique without touching the writer's lock, and
    // `dispatched_at` is stamped so these synthetic rows never enter the REALTIME lane: this
    // suite is exercising the notification consumer, and leaving its fixtures undispatched would
    // hand the dispatcher's own timing-sensitive tests a backlog to wade through.
    sqlx::query(
        "INSERT INTO ever_now_outbox (id, topic, seq, event_type, data, dispatched_at)
         VALUES ($1, $2, 1, $3, $4, now())",
    )
    .bind(&id)
    .bind(unique("test-topic"))
    .bind(event_type)
    .bind(data)
    .execute(&mut *conn)
    .await
    .expect("outbox insert");
    id
}

/// Drains the stream until `event_id` is marked done — other suites leave events behind, and this
/// test must not depend on being alone in the database.
///
/// # Why a deadline rather than a fixed number of passes
///
/// A fixed number of passes (50, then panic) is a bound on the wrong quantity: a pass
/// claims the oldest unhandled rows, so how many passes are needed depends on how much OTHER
/// suites have written to `ever_now_outbox` ahead of this fixture, and `cargo test --workspace` runs
/// those suites concurrently against one database. Under load such a budget runs out with the
/// fan-out still working perfectly, which is a flake: red on CI, green on every local run.
///
/// So the loop is bounded by WALL CLOCK and nothing else, and it sleeps briefly between passes.
///
/// # Why not "stop when a pass handles nothing"
///
/// A pass that handles nothing does not mean there is no work. `notify_pass` selects
/// `FOR UPDATE … SKIP LOCKED`, so while a concurrent pass holds the rows — the three tests in this
/// file run at once, each draining the same queue — every other pass selects zero rows, claims
/// nothing, and returns `handled: 0` in milliseconds. Treating five of those as "stalled" turns
/// contention into a failure: six passes can finish in under half a second with **a hundred rows
/// still unhandled**, which is contention, not exhaustion. A fixed pass budget tolerates this only
/// by accident, through sheer count.
///
/// A deadline is the honest bound. It tolerates any amount of contention or backlog, and it still
/// fails — rather than hanging — on a fan-out that genuinely cannot make progress.
///
/// The failure message reports what was actually left, because "never reached" told whoever hit it
/// nothing about whether the event was skipped, still queued behind a backlog, or claimed by a
/// concurrent pass that then failed to mail. That diagnostic is what identified the contention
/// above, on the first CI run that hit it.
async fn drain_until_done(conn: &mut PgConnection, event_id: &str) {
    if let Err(diagnosis) =
        drain_until_done_within(conn, event_id, std::time::Duration::from_secs(60)).await
    {
        panic!("{diagnosis}");
    }
}

/// Returns its diagnosis as an `Err` rather than panicking, so a caller can assert on GIVING UP.
///
/// The version that panicked forced its own test to be `#[should_panic]`, and that test then had to
/// emit the expected message itself when no database was configured — so a run that never executed
/// reported a pass. That is the failure mode this whole file exists to avoid, reproduced in the
/// control meant to guard it. Returning a value lets the no-database case skip like every other
/// test here, and lets the caller assert on the diagnosis rather than on a substring of a panic.
async fn drain_until_done_within(
    conn: &mut PgConnection,
    event_id: &str,
    budget: std::time::Duration,
) -> core::result::Result<(), String> {
    /// How long ONE pass may take before it is called stuck rather than slow.
    ///
    /// Deliberately far above any healthy pass — they take milliseconds — because the only thing
    /// this distinguishes is "returned eventually" from "never returns". Anything tighter starts
    /// accusing a busy consumer of deadlocking.
    const PASS_MUST_RETURN_WITHIN: std::time::Duration = std::time::Duration::from_secs(30);

    let deadline = std::time::Instant::now() + budget;
    let mut idle = 0;
    let mut passes = 0;
    let mut handled_total = 0;

    loop {
        // The budget is checked HERE, at the top, so an expired one falls through to the
        // diagnostics below rather than being reported as a hung pass. Checking it only after the
        // await — which is what I wrote first — meant the last iteration always wrapped the pass in
        // a zero-length timeout and blamed the consumer for the clock running out.
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            break;
        }

        // The pass is wrapped rather than merely followed by a deadline check. A check after the
        // await can only fire on a pass that RETURNED; a pass blocked forever on a row lock never
        // reaches it, and the test hangs until the harness kills it — which reads as CI
        // infrastructure trouble rather than as the deadlock it would be.
        //
        // The wrap uses its OWN generous constant rather than the time left in the budget, and that
        // distinction is not cosmetic. Passing `left` gave the final pass of every run whatever
        // milliseconds happened to remain, so a perfectly healthy pass that was merely RUNNING when
        // the budget expired got reported as a hang — the push gate caught exactly that, and "58
        // passes had completed, handling 289 events" describes a busy consumer, not a stuck one.
        // Budget expiry is the loop's business and is handled above; this timeout answers the
        // different question of whether a single pass can still return at all.
        let Ok(result) = tokio::time::timeout(
            PASS_MUST_RETURN_WITHIN,
            notify_pass(conn, "http://web.test", 500),
        )
        .await
        else {
            // Deliberately not querying for diagnostics here: the connection was mid-statement when
            // the future was cancelled, and asking it a question now would most likely report the
            // cancellation rather than the state. That a pass hung IS the finding.
            return Err(format!(
                "a notify pass did not return within {PASS_MUST_RETURN_WITHIN:?} while waiting for \
                 event {event_id} ({passes} passes had completed, handling {handled_total} \
                 event(s)). A pass that blocks rather than returning empty means a lock is held by \
                 something that is not committing."
            ));
        };
        let report = result.expect("pass");
        passes += 1;
        handled_total += report.handled;

        let done: bool =
            sqlx::query("SELECT EXISTS(SELECT 1 FROM p_notify.done WHERE outbox_id = $1) AS d")
                .bind(event_id)
                .fetch_one(&mut *conn)
                .await
                .expect("done check")
                .try_get("d")
                .expect("column");
        if done {
            return Ok(());
        }

        // A pass that claimed nothing was almost certainly blocked by a concurrent one holding the
        // rows. Spinning on it burns CPU and keeps this connection contending; a short sleep lets
        // the other pass commit and hand the work over.
        if report.handled == 0 {
            idle += 1;
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        } else {
            idle = 0;
        }
    }

    // One last look before calling it a failure. A concurrent pass may have claimed and completed
    // this event between the loop’s final check and the clock running out — a real outcome, arriving
    // a few milliseconds late, that the diagnostics below would otherwise report as a broken
    // fan-out.
    //
    // # One statement, one snapshot
    //
    // The three facts below — was my event handled, how much is still unhandled, does my row even
    // exist — are not three separate queries. Under READ COMMITTED each would take its own
    // snapshot, so a concurrent pass committing between them could produce a message whose parts
    // contradict one another: "0 still unhandled" beside "the row IS present and not done"
    // describes a database that never existed at any instant. A diagnosis nobody can trust is worse than a terse one,
    // because it sends the reader after a state that was never real.
    //
    // One statement answers all three at once, so whatever it prints was true together.
    let snapshot = sqlx::query(
        "SELECT
             EXISTS(SELECT 1 FROM p_notify.done WHERE outbox_id = $1)  AS done,
             EXISTS(SELECT 1 FROM ever_now_outbox  WHERE id = $1)          AS mine_exists,
             (SELECT count(*)::bigint FROM ever_now_outbox o
                LEFT JOIN p_notify.done d ON d.outbox_id = o.id
               WHERE d.outbox_id IS NULL)                              AS remaining",
    )
    .bind(event_id)
    .fetch_one(&mut *conn)
    .await
    .expect("terminal snapshot");
    let done_after_all: bool = snapshot.try_get("done").expect("column");
    let mine_exists: bool = snapshot.try_get("mine_exists").expect("column");
    let remaining: i64 = snapshot.try_get("remaining").expect("column");

    if done_after_all {
        return Ok(());
    }

    {
        Err(format!(
            "the fan-out never reached event {event_id} within the budget: {passes} passes handled \
             {handled_total} event(s), the last {idle} of them claiming nothing, {remaining} still \
             unhandled in the outbox. The event row itself {} in `ever_now_outbox`. A large backlog \
             with idle passes is contention on `SKIP LOCKED`, not a broken fan-out — raise the \
             budget. A backlog of zero with the row present means a concurrent pass claimed it and \
             did not mail it, which IS a bug in the consumer.",
            if mine_exists {
                "IS present"
            } else {
                "is MISSING"
            }
        ))
    }
}

async fn mail_count(conn: &mut PgConnection, to: &str) -> i64 {
    sqlx::query("SELECT COUNT(*)::bigint AS n FROM mail_outbox WHERE to_email = $1")
        .bind(to)
        .fetch_one(&mut *conn)
        .await
        .expect("count")
        .try_get("n")
        .expect("column")
}

/// A buy-now sale tells both sides — the lane that mailed NOBODY.
///
/// This fixture is the buy-now payload verbatim: it carries `sale` and NOT `auction`,
/// because `crates/plugins/auction/src/engine.rs` publishes `auction` only from the
/// auction-close site. When the fan-out keyed its dedupe tuple on `auction` alone, this
/// lane resolved no source key, returned an empty mail list, marked the event done and
/// mailed neither party — silently, with a green build. That is what this test caught.
#[tokio::test]
async fn a_buy_now_sale_tells_both_sides_exactly_once() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let buyer_email = format!("{}@example.test", unique("buyer"));
    let seller_email = format!("{}@example.test", unique("seller"));
    let seller_handle = unique("sold");
    let buyer_id = insert_account(&mut conn, &buyer_email, None).await;
    insert_account(&mut conn, &seller_email, Some(&seller_handle)).await;

    let event = insert_event(
        &mut conn,
        "time.slot_won",
        serde_json::json!({
            // No "auction": this is the buy-now shape.
            "sale": unique("buynow-capture"),
            "seller": seller_handle,
            "buyer": buyer_id,
            "amount_minor": 6_000,
            "currency": "USD",
            "escrow": false,
            "slot": { "start": "2026-09-01T15:00:00Z", "end": "2026-09-01T16:00:00Z" },
        }),
    )
    .await;
    drain_until_done(&mut conn, &event).await;

    assert_eq!(
        mail_count(&mut conn, &buyer_email).await,
        1,
        "the buyer is told"
    );
    assert_eq!(
        mail_count(&mut conn, &seller_email).await,
        1,
        "the seller is told"
    );
    let won_mail = sqlx::query("SELECT subject, body FROM mail_outbox WHERE to_email = $1")
        .bind(&buyer_email)
        .fetch_one(&mut *conn)
        .await
        .expect("mail");
    let subject: String = won_mail.try_get("subject").expect("subject");
    let body: String = won_mail.try_get("body").expect("body");
    assert!(
        subject.contains("You won"),
        "subject says what happened: {subject}"
    );
    // The slot as a PERSON reads it, not the machine stamp `2026-09-01T15:00:00Z` concatenated
    // straight into the sentence: the window is rendered through the one formatter in
    // `ever-now-core`, so the page and the mail about a single slot cannot print it two ways. The
    // mail carries this event's exact window and a door back in, so the assertion names the exact
    // string, and both ends of the window rather than only the start.
    assert!(
        body.contains("2026-09-01 15:00–16:00 UTC") && body.contains("http://web.test/dashboard"),
        "the mail carries the exact slot and the door back in: {body}"
    );

    // Told exactly ONCE: a second pass re-reads nothing — the done marker is the dedupe.
    notify_pass(&mut conn, "http://web.test", 500)
        .await
        .expect("pass");
    assert_eq!(mail_count(&mut conn, &buyer_email).await, 1);
    assert_eq!(mail_count(&mut conn, &seller_email).await, 1);
}

#[tokio::test]
async fn an_outbid_nudges_the_displaced_account_and_a_guest_silently_cannot_be() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let displaced_email = format!("{}@example.test", unique("displaced"));
    let displaced_id = insert_account(&mut conn, &displaced_email, None).await;
    let seller = unique("auctioneer");
    // A hold-lane movement with NO `ever_now_rail_call` row: booked, not yet dispatched. The
    // honest position for it is "we have not heard back", and the assertions below require
    // exactly that rather than a claim the rail has not made.
    let displaced_movement = unique("money.hold_released|fake:hold");

    let account_event = insert_event(
        &mut conn,
        "auction.bid_leading",
        serde_json::json!({
            "seller": seller,
            "amount_minor": 8_000,
            "minimum_next_bid_minor": 8_400,
            "currency": "USD",
            // The engine publishes the CHARGE and the movement key beside the bid; the
            // money-state sentence is a function of that movement's rail row.
            "displaced": {
                "bidder": displaced_id,
                "amount_minor": 7_000,
                "charged_minor": 7_350,
                "movement_key": displaced_movement,
            },
        }),
    )
    .await;
    // The control: the same event shape with a guest bidder — no account, no address, no mail.
    let guest_event = insert_event(
        &mut conn,
        "auction.bid_leading",
        serde_json::json!({
            "seller": seller,
            "amount_minor": 9_000,
            "minimum_next_bid_minor": 9_450,
            "currency": "USD",
            "displaced": {
                "bidder": "guest-abc123",
                "amount_minor": 8_000,
                "charged_minor": 8_400,
                "movement_key": unique("money.hold_released|fake:guest"),
            },
        }),
    )
    .await;
    drain_until_done(&mut conn, &account_event).await;
    drain_until_done(&mut conn, &guest_event).await;

    assert_eq!(mail_count(&mut conn, &displaced_email).await, 1);
    let mail = sqlx::query("SELECT subject, body FROM mail_outbox WHERE to_email = $1")
        .bind(&displaced_email)
        .fetch_one(&mut *conn)
        .await
        .expect("mail");
    let subject: String = mail.try_get("subject").expect("subject");
    let body: String = mail.try_get("body").expect("body");
    assert!(subject.contains("Outbid"), "{subject}");
    assert!(
        body.contains("no longer the leading bidder")
            && body.contains(&format!("http://web.test/@{seller}")),
        "the money-state line and the rebid door: {body}"
    );
    // Requiring the words "released back" would make this a test that enforced a false
    // statement: the capture lane REFUNDS a displaced leader rather than releasing, and where the
    // money is belongs to the rail, so "nothing of yours is held" is not the mail's to promise in
    // either lane. Asserting their ABSENCE is what stops the sentence coming
    // back the next time somebody wants the mail to sound more reassuring.
    assert!(
        !body.contains("released back") && !body.contains("nothing of yours is held"),
        "the nudge must not tell a bidder where their money is — this code cannot know: {body}"
    );
    assert!(
        body.contains("$84.00"),
        "the nudge names the exact retake amount: {body}"
    );
}

/// Concurrent passes over a batch mail each event once.
///
/// **What this test does not do, stated plainly: it does not reproduce the race that motivated
/// the claim-first ordering in `notify_pass`.** That race needs a pass whose statement snapshot
/// predates another pass's commit while the row lock is already released — a window that opens
/// when the scan is long, which is what the shared test database (thousands of accumulated outbox
/// rows) gave the push gate when it caught a doubled mail. Both this version and a single-event
/// version pass with the ordering removed, so neither is evidence for it; the evidence is the
/// gate's own failure, and the argument is in `notify_pass`'s doc comment.
///
/// What it IS: a real concurrency smoke test. Two passes on separate connections, small batches,
/// many rounds — it catches a gross regression (a marker that stops being written, a mail written
/// outside the claim) and it holds the exactly-once contract under genuine parallelism.
/// Enough events that the two passes keep meeting on the same rows rather than each draining in
/// one go — and no more. This suite shares a database with the whole workspace, and a heavier
/// version of this test starved the realtime dispatcher's timing-sensitive integration tests into
/// failing. A smoke test that breaks its neighbours is not worth its coverage.
const RACED_EVENTS: i64 = 12;

#[tokio::test]
async fn passes_racing_a_batch_mail_each_event_once() {
    let Some(pool) = pool().await else { return };
    let mut setup = pool.acquire().await.expect("connection");

    let email = format!("{}@example.test", unique("raced"));
    let buyer_id = insert_account(&mut setup, &email, None).await;
    let seller_handle = unique("raced-seller");
    insert_account(
        &mut setup,
        &format!("{seller_handle}@example.test"),
        Some(&seller_handle),
    )
    .await;

    let mut ids = Vec::new();
    for _ in 0..RACED_EVENTS {
        ids.push(
            insert_event(
                &mut setup,
                "time.slot_won",
                serde_json::json!({
                    // A DISTINCT sale per event. Twelve copies of one sale is not what this
                    // test means by "twelve events": under FR-004 the logical dedupe would
                    // correctly collapse them to one mail, and the concurrency property
                    // would go untested behind a green assertion.
                    "sale": unique("raced-capture"),
                    "seller": seller_handle,
                    "buyer": buyer_id,
                    "amount_minor": 6_000,
                    "currency": "USD",
                    "escrow": false,
                    "slot": { "start": "2026-09-01T15:00:00Z", "end": "2026-09-01T16:00:00Z" },
                }),
            )
            .await,
        );
    }
    drop(setup);

    // Separate connections, spawned together, with a batch size well under the event count so the
    // two passes keep meeting each other on the same rows rather than each draining in one go.
    let (left, right) = (pool.clone(), pool.clone());
    let racer = |pool: PgPool| async move {
        let mut conn = pool.acquire().await.expect("connection");
        for _ in 0..12 {
            notify_pass(&mut conn, "http://web.test", 10)
                .await
                .expect("pass");
        }
    };
    let (one, two) = (tokio::spawn(racer(left)), tokio::spawn(racer(right)));
    one.await.expect("left pass");
    two.await.expect("right pass");

    let mut conn = pool.acquire().await.expect("connection");
    for id in &ids {
        drain_until_done(&mut conn, id).await;
    }
    // The buyer is mailed once per won slot: 60 events, 60 mails, however the passes interleaved.
    assert_eq!(
        mail_count(&mut conn, &email).await,
        RACED_EVENTS,
        "each event mails exactly once, whichever pass claimed it"
    );
}

/// The drain still gives up, and says what it saw.
///
/// Bounding the loop by wall clock removes a false failure and could just as easily remove the true
/// one: a loop that only ends on success is a hang, and a hang in CI reads as an infrastructure
/// problem rather than as the broken fan-out it would actually be. So this asks the drain for an
/// event that does not exist and requires it to give up.
///
/// It asserts on a RETURNED value rather than on a panic, and that is the whole point of the
/// signature change. As `#[should_panic]` it had to emit the expected message itself when no
/// database was configured — meaning a run that never executed reported a pass, which is exactly
/// the failure this file is full of warnings about, reproduced inside the control meant to guard
/// against it. Now the no-database case skips like every other test here.
#[tokio::test]
async fn the_drain_gives_up_on_an_event_that_will_never_arrive() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let absent = Ulid::new().to_string();

    // A short budget: this proves the loop GIVES UP, and sixty seconds of proving it would be
    // sixty seconds on every CI run.
    let verdict =
        drain_until_done_within(&mut conn, &absent, std::time::Duration::from_secs(3)).await;

    let diagnosis = verdict.expect_err("an event that does not exist must never be reported done");
    assert!(
        diagnosis.contains("the fan-out never reached event"),
        "the give-up must be the budget expiring, not a pass hanging: {diagnosis}"
    );
    assert!(
        diagnosis.contains("is MISSING"),
        "and it must say the row was absent, which is the fact that explains this run: {diagnosis}"
    );
}

/// The drain survives another worker holding the rows, and finishes once they are released.
///
/// This is why counting idle passes is the wrong heuristic. `notify_pass` selects
/// `FOR UPDATE … SKIP LOCKED`, so while another transaction holds the outbox rows every pass
/// selects nothing, claims nothing, and returns in milliseconds — indistinguishable from "no work
/// left" if you are counting idle passes: six passes can finish in under half a second with a
/// hundred rows still unhandled.
///
/// So the contention is made deterministic rather than hoped for. A second connection locks the
/// event's own row and holds it while the drain runs, then releases; the drain must ride that out
/// and finish. Without the release it would hit its budget, which is what the give-up test covers.
#[tokio::test]
async fn the_drain_rides_out_another_worker_holding_the_rows() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let email = format!("{}@example.test", unique("held"));
    let handle = unique("heldseller");
    let buyer = insert_account(&mut conn, &email, None).await;
    insert_account(
        &mut conn,
        &format!("{}@example.test", unique("heldsell")),
        Some(&handle),
    )
    .await;
    let event = insert_event(
        &mut conn,
        "time.slot_won",
        serde_json::json!({
            "sale": unique("held-capture"),
            "seller": handle,
            "buyer": buyer,
            "amount_minor": 6_000,
            "currency": "USD",
            "escrow": false,
            "slot": { "start": "2026-09-01T15:00:00Z", "end": "2026-09-01T16:00:00Z" },
        }),
    )
    .await;

    // A second connection takes the row and sits on it, exactly as a concurrent pass would.
    //
    // The drain does not start until the lock is actually HELD. Spawning the holder and proceeding
    // would race: on a loaded machine the drain can finish before the holder's `FOR UPDATE` even
    // executes, and the test then passes without ever meeting the contention it exists to prove —
    // green for the one reason that would make it worthless.
    let holder_pool = pool.clone();
    let held = event.clone();
    let (locked_tx, locked_rx) = tokio::sync::oneshot::channel();
    let holder = tokio::spawn(async move {
        let mut holder_conn = holder_pool.acquire().await.expect("holder connection");
        let mut tx = sqlx::Acquire::begin(&mut *holder_conn)
            .await
            .expect("holder begin");
        sqlx::query("SELECT id FROM ever_now_outbox WHERE id = $1 FOR UPDATE")
            .bind(&held)
            .fetch_one(&mut *tx)
            .await
            .expect("hold the row");
        locked_tx.send(()).expect("the drain is waiting for this");
        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
        tx.rollback().await.expect("release");
    });
    locked_rx.await.expect("the holder took the lock");

    // Long enough to outlast the hold and no longer: if the drain cannot ride out 600 ms of
    // contention this fails rather than passing slowly.
    drain_until_done_within(&mut conn, &event, std::time::Duration::from_secs(20))
        .await
        .expect("the drain must ride out a 600 ms hold rather than give up on it");
    holder.await.expect("the holder finished");

    assert_eq!(
        mail_count(&mut conn, &email).await,
        1,
        "the buyer is mailed exactly once, contention or not"
    );
}

// ---------------------------------------------------------------------------------------------
// The money-state line, the logical dedupe, D86's contact exchange, refunds, appeals, relay.
// ---------------------------------------------------------------------------------------------

/// A `ever_now_rail_call` row in a chosen state, so a money-state assertion has a FACT under it.
///
/// The columns that are not the point get plausible constants; `state` and `resolution_kind` are
/// the two this suite varies, because they are the two `rail_calls::position` reads.
async fn insert_rail_call(
    conn: &mut PgConnection,
    movement_key: &str,
    state: &str,
    resolution: Option<&str>,
) {
    sqlx::query(
        "INSERT INTO ever_now_rail_call
             (movement_key, entry_id, entry_ulid, op, rail, plugin, command, state,
              idempotency_key, resolution_kind, resolved_at)
         VALUES ($1, 0, $2, 'refund', 'fake', 'auction', '{}'::jsonb, $3, $2, $4,
                 CASE WHEN $4::text IS NULL THEN NULL ELSE now() END)",
    )
    .bind(movement_key)
    .bind(Ulid::new().to_string())
    .bind(state)
    .bind(resolution)
    .execute(&mut *conn)
    .await
    .expect("rail call insert");
}

/// The one mail sent to an address, or a panic naming what went wrong.
async fn one_mail(conn: &mut PgConnection, to: &str) -> (String, String) {
    let row = sqlx::query("SELECT subject, body FROM mail_outbox WHERE to_email = $1")
        .bind(to)
        .fetch_one(&mut *conn)
        .await
        .unwrap_or_else(|e| panic!("expected exactly one mail to {to}: {e}"));
    (
        row.try_get("subject").expect("subject"),
        row.try_get("body").expect("body"),
    )
}

/// Posts one displacement and returns the body of the mail it produced.
async fn outbid_body(
    conn: &mut PgConnection,
    movement_key: &str,
    email: &str,
    bidder: &str,
) -> String {
    let event = insert_event(
        conn,
        "auction.bid_leading",
        serde_json::json!({
            "auction": unique("round"),
            "seller": unique("seller"),
            "amount_minor": 9_000,
            "minimum_next_bid_minor": 9_450,
            "currency": "USD",
            "displaced": {
                "bidder": bidder,
                "amount_minor": 7_000,
                "charged_minor": 7_350,
                "movement_key": movement_key,
            },
        }),
    )
    .await;
    drain_until_done(conn, &event).await;
    one_mail(conn, email).await.1
}

/// **The rule, at integration level: the sentence is a function of the rail row.**
///
/// `crates/core/src/money_position.rs` proves the wording is total over the five positions. This
/// proves the *position* comes from the database — that a displaced bidder's mail changes when,
/// and only when, `ever_now_rail_call` changes. Without this, `MoneyPosition::line` could be perfect
/// and every mail could still be rendered from one constant.
///
/// Three refund-lane displacements, three different rail states, three different sentences.
#[tokio::test]
async fn an_outbid_mail_states_the_money_position_the_rail_row_carries() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    // A movement with NO row: booked, not dispatched. The honest answer is "not sent yet".
    let unsent = format!("money.refund|auction:{}", unique("unsent"));
    let unsent_email = format!("{}@example.test", unique("unsent"));
    let unsent_id = insert_account(&mut conn, &unsent_email, None).await;
    let unsent_body = outbid_body(&mut conn, &unsent, &unsent_email, &unsent_id).await;

    // A refund the rail CONFIRMED reached the buyer.
    let settled = format!("money.refund|auction:{}", unique("settled"));
    insert_rail_call(&mut conn, &settled, "succeeded", Some("refund_settled")).await;
    let settled_email = format!("{}@example.test", unique("settled"));
    let settled_id = insert_account(&mut conn, &settled_email, None).await;
    let settled_body = outbid_body(&mut conn, &settled, &settled_email, &settled_id).await;

    // A refund the rail could not deliver.
    let failed = format!("money.refund|auction:{}", unique("failed"));
    insert_rail_call(&mut conn, &failed, "succeeded", Some("refund_failed")).await;
    let failed_email = format!("{}@example.test", unique("failed"));
    let failed_id = insert_account(&mut conn, &failed_email, None).await;
    let failed_body = outbid_body(&mut conn, &failed, &failed_email, &failed_id).await;

    // The absence assertion: no unconfirmed movement claims the money arrived.
    for (label, body) in [("unsent", &unsent_body), ("failed", &failed_body)] {
        assert!(
            !body.contains("has reached the card"),
            "{label} claims an arrival the rail never reported: {body}"
        );
    }
    assert!(
        unsent_body.contains("has not been sent yet"),
        "an undispatched refund says so: {unsent_body}"
    );
    assert!(
        failed_body.contains("could not be returned"),
        "a failed refund says so: {failed_body}"
    );

    // **The control (rule 2.1).** Every assertion above would pass on a fan-out that rendered an
    // empty body, or one that always said "not sent yet". The settled row — the ONLY one carrying
    // the fact — must state the arrival in as many words.
    assert!(
        settled_body.contains("has reached the card you paid with"),
        "the one movement the rail confirmed must say so, or the three above prove nothing: \
         {settled_body}"
    );
    // And all three quote the CHARGE (bid 70.00 + fee = 73.50), never the bare bid.
    for (label, body) in [
        ("unsent", &unsent_body),
        ("settled", &settled_body),
        ("failed", &failed_body),
    ] {
        assert!(
            body.contains("$73.50") && !body.contains("$70.00"),
            "{label} must quote the charged sum, not the bid: {body}"
        );
    }
}

/// **The replay control the scope names: one source fact, one mail, however many outbox rows.**
///
/// `p_notify.done` is keyed on the outbox row, so a re-emitted domain fact — a replayed job, a
/// re-run close, a backfill — is a NEW row with a new ULID and `done` is empty for it. Without a
/// second key that mails the same person the same thing again. This drives exactly that: the same
/// sale published twice, as two distinct outbox rows.
#[tokio::test]
async fn a_replayed_sale_writes_no_second_mail_and_no_second_notification_row() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let buyer_email = format!("{}@example.test", unique("replay-buyer"));
    let seller_email = format!("{}@example.test", unique("replay-seller"));
    let seller_handle = unique("replayed");
    let buyer_id = insert_account(&mut conn, &buyer_email, None).await;
    insert_account(&mut conn, &seller_email, Some(&seller_handle)).await;

    let sale = unique("replayed-capture");
    let payload = serde_json::json!({
        "sale": sale,
        "seller": seller_handle,
        "buyer": buyer_id,
        "amount_minor": 6_000,
        "currency": "USD",
        "escrow": false,
        "slot": { "start": "2026-09-01T15:00:00Z", "end": "2026-09-01T16:00:00Z" },
    });

    let first = insert_event(&mut conn, "time.slot_won", payload.clone()).await;
    drain_until_done(&mut conn, &first).await;
    // The SAME fact, re-emitted. A different outbox id, so `done` cannot suppress it.
    let replay = insert_event(&mut conn, "time.slot_won", payload).await;
    drain_until_done(&mut conn, &replay).await;

    assert_ne!(
        first, replay,
        "the replay must be a genuinely different row"
    );
    assert_eq!(
        mail_count(&mut conn, &buyer_email).await,
        1,
        "the buyer is told once about one sale, not once per outbox row"
    );
    assert_eq!(
        mail_count(&mut conn, &seller_email).await,
        1,
        "and so is the seller"
    );
    let rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM p_notify.notification WHERE source_key = $1")
            .bind(&sale)
            .fetch_one(&mut *conn)
            .await
            .expect("count");
    assert_eq!(rows, 2, "one notification row per side of one sale");

    // **The control.** Every assertion above passes on a fan-out that stopped mailing entirely
    // after the first event — or on one that never mailed at all. A DIFFERENT sale to the same
    // people must still get through.
    let second_sale = insert_event(
        &mut conn,
        "time.slot_won",
        serde_json::json!({
            "sale": unique("second-capture"),
            "seller": seller_handle,
            "buyer": buyer_id,
            "amount_minor": 7_000,
            "currency": "USD",
            "escrow": false,
            "slot": { "start": "2026-09-02T15:00:00Z", "end": "2026-09-02T16:00:00Z" },
        }),
    )
    .await;
    drain_until_done(&mut conn, &second_sale).await;
    assert_eq!(
        mail_count(&mut conn, &buyer_email).await,
        2,
        "a second SALE is a second fact and must mail: without this the dedupe assertions above \
         would pass on a lane that had simply stopped"
    );
}

/// D86: at settlement the seller is given the buyer's email and handle — and never their ULID.
#[tokio::test]
async fn the_contact_exchange_gives_the_seller_an_address_and_never_the_buyers_ulid() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let buyer_email = format!("{}@example.test", unique("d86-buyer"));
    let seller_email = format!("{}@example.test", unique("d86-seller"));
    let seller_handle = unique("d86seller");
    let buyer_handle = unique("d86buyer");
    let buyer_id = insert_account(&mut conn, &buyer_email, Some(&buyer_handle)).await;
    insert_account(&mut conn, &seller_email, Some(&seller_handle)).await;

    let slot_id = unique("slot");
    let event = insert_event(
        &mut conn,
        "slot.contact_exchange_ready",
        serde_json::json!({
            "slot": slot_id,
            "seller": seller_handle,
            "buyer": buyer_id,
            "slot_window": { "start": "2026-09-04T10:00:00Z", "end": "2026-09-04T11:00:00Z" },
        }),
    )
    .await;
    drain_until_done(&mut conn, &event).await;

    let (subject, seller_body) = one_mail(&mut conn, &seller_email).await;
    assert!(
        seller_body.contains(&buyer_email),
        "D86.1: the seller is given the buyer's email: {seller_body}"
    );
    assert!(
        seller_body.contains(&buyer_handle),
        "D86.3: and their handle, when they have one: {seller_body}"
    );
    // D86 consequence 1, as an assertion rather than as a review note.
    assert!(
        !seller_body.contains(&buyer_id),
        "the raw account ULID must not appear anywhere in the mail: {seller_body}"
    );
    assert!(subject.contains("contact"), "{subject}");

    // Both sides are told (N9's audience is `slot.counterparties`).
    let (_, buyer_body) = one_mail(&mut conn, &buyer_email).await;
    assert!(
        buyer_body.contains(&seller_handle),
        "the buyer is told who they are meeting: {buyer_body}"
    );

    // **The control for the ULID assertion**, which is on `seller_body` above — so the control has
    // to be on `seller_body` too. `!contains(ulid)` passes trivially on an empty body and on a mail
    // that was never written; the two assertions on the SAME mail carrying the buyer's email and
    // handle are what make the ULID's absence a choice rather than a vacancy, and they are stated
    // again here rather than left to a reader to find.
    assert!(
        seller_body.contains(&buyer_email) && seller_body.contains(&buyer_handle),
        "the seller's mail is populated, so the ULID's absence from it is a decision: {seller_body}"
    );
    // And the same for the buyer's, which carries the slot window from the same event — in the
    // human format the templates share with the web app, not as a raw RFC3339 stamp. It is the
    // event's own window, so this cannot pass on an empty body or on a mail rendered from a
    // different booking.
    assert!(
        buyer_body.contains("2026-09-04 10:00–11:00 UTC"),
        "the buyer's mail is rendered from the event, not empty: {buyer_body}"
    );
}

/// D86 consequence 6: a buyer with no handle renders as a real state, never an empty string.
#[tokio::test]
async fn a_buyer_with_no_handle_is_a_stated_absence_not_a_blank() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let buyer_email = format!("{}@example.test", unique("nohandle-buyer"));
    let seller_email = format!("{}@example.test", unique("nohandle-seller"));
    let seller_handle = unique("nohandleseller");
    // The common case: `handle` is NULL until first listing, because a buyer needs no handle.
    let buyer_id = insert_account(&mut conn, &buyer_email, None).await;
    insert_account(&mut conn, &seller_email, Some(&seller_handle)).await;

    let event = insert_event(
        &mut conn,
        "slot.contact_exchange_ready",
        serde_json::json!({
            "slot": unique("slot"),
            "seller": seller_handle,
            "buyer": buyer_id,
            "slot_window": { "start": "2026-09-05T10:00:00Z", "end": "2026-09-05T11:00:00Z" },
        }),
    )
    .await;
    drain_until_done(&mut conn, &event).await;

    let (_, body) = one_mail(&mut conn, &seller_email).await;
    assert!(
        body.contains(&buyer_email),
        "the address is the whole point of the exchange: {body}"
    );
    assert!(
        !body.contains(&buyer_id),
        "and it is never joined by the ULID: {body}"
    );
    assert!(
        body.contains("no Ever Now handle"),
        "the absent handle is a sentence, not a blank line: {body}"
    );
}

/// The refund lane: three rail facts, three mails, none of them ahead of the rail.
#[tokio::test]
async fn refund_mail_never_runs_ahead_of_the_rail() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let email = format!("{}@example.test", unique("refunded"));
    let payer = insert_account(&mut conn, &email, None).await;

    // Started: dispatched, no answer yet.
    let started_key = format!("money.refund|auction:{}", unique("started"));
    insert_rail_call(&mut conn, &started_key, "in_flight", None).await;
    // Settled: the rail confirmed it landed.
    let settled_key = format!("money.refund|auction:{}", unique("done"));
    insert_rail_call(&mut conn, &settled_key, "succeeded", Some("refund_settled")).await;
    // Failed: the rail could not deliver it.
    let failed_key = format!("money.refund|auction:{}", unique("bad"));
    insert_rail_call(&mut conn, &failed_key, "succeeded", Some("refund_failed")).await;

    for (event_type, key) in [
        ("money.refund_started", &started_key),
        ("money.refund_settled", &settled_key),
        ("money.refund_failed", &failed_key),
    ] {
        let event = insert_event(
            &mut conn,
            event_type,
            serde_json::json!({
                "payer": payer,
                "movement_key": key,
                "amount_minor": 7_350,
                "currency": "USD",
            }),
        )
        .await;
        drain_until_done(&mut conn, &event).await;
    }

    let bodies: Vec<String> =
        sqlx::query("SELECT subject, body FROM mail_outbox WHERE to_email = $1 ORDER BY id")
            .bind(&email)
            .fetch_all(&mut *conn)
            .await
            .expect("mails")
            .iter()
            .map(|row| {
                let subject: String = row.try_get("subject").expect("subject");
                let body: String = row.try_get("body").expect("body");
                format!("{subject}\n{body}")
            })
            .collect();
    assert_eq!(bodies.len(), 3, "one mail per refund fact");

    assert!(
        bodies[0].contains("has been asked for") && !bodies[0].contains("has reached"),
        "a started refund is not an arrived one: {}",
        bodies[0]
    );
    assert!(
        bodies[2].contains("could not be returned") && !bodies[2].contains("has reached"),
        "a failed refund is not an arrived one: {}",
        bodies[2]
    );
    // **The control.** Both assertions above pass on empty bodies; the settled one must say the
    // words the other two are forbidden.
    assert!(
        bodies[1].contains("has reached the card you paid with"),
        "the settled refund states the arrival: {}",
        bodies[1]
    );
    // The draft-review banner D81 once appended to every money mail was lifted, and nothing of it
    // stays in the codebase. The three assertions above are the control: each
    // body demonstrably carries its refund sentence, so an absence here is a fact about the mail.
    for body in &bodies {
        for fragment in [
            "Draft for owner review",
            "not yet legal advice",
            "do not launch payments",
        ] {
            assert!(
                !body.contains(fragment),
                "the lifted draft-review banner is back on a money mail ({fragment}): {body}"
            );
        }
    }
}

/// An appeal opening and its ruling reach the parties — and neither asserts a money movement.
#[tokio::test]
async fn an_appeal_tells_the_seller_it_opened_and_both_sides_how_it_was_ruled() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let seller_email = format!("{}@example.test", unique("appeal-seller"));
    let buyer_email = format!("{}@example.test", unique("appeal-buyer"));
    let seller_handle = unique("appealseller");
    insert_account(&mut conn, &seller_email, Some(&seller_handle)).await;
    let buyer_id = insert_account(&mut conn, &buyer_email, None).await;
    let slot_id = unique("appeal-slot");

    let window =
        serde_json::json!({ "start": "2026-09-01T15:00:00Z", "end": "2026-09-01T16:00:00Z" });
    let hours = "2026-09-01 15:00–16:00 UTC";

    let opened = insert_event(
        &mut conn,
        "escrow.disputed",
        serde_json::json!({
            "slot": slot_id, "seller": seller_handle, "buyer": buyer_id, "slot_window": window,
        }),
    )
    .await;
    drain_until_done(&mut conn, &opened).await;
    let (subject, body) = one_mail(&mut conn, &seller_email).await;
    assert!(subject.contains("refused"), "{subject}");
    assert!(
        subject.contains(hours) && body.contains(hours) && !body.contains(&slot_id),
        "the mail names the booking by its hours: {subject} / {body}"
    );
    // D86's naming constraint, in the copy: never "the window", because D25's settlement window
    // and D79's refusal window are the same number on opposite sides of the slot.
    assert!(
        body.contains("refusal window"),
        "the window is named: {body}"
    );
    // D109 allows evidence files and nothing takes one yet: "attach" would send a seller looking
    // for a file picker. It is this mail's limit, never the product's: a profile picture is an
    // upload, so "Ever Now accepts no uploads" would be false.
    assert!(
        !body.contains("attach") && body.contains("no place to send an evidence file yet"),
        "no evidence control exists, and the mail says so: {body}"
    );
    assert!(
        !body.contains("no uploads") && !body.contains("Links only"),
        "the mail claims no product-wide ban on files: {body}"
    );
    // 🛑 The appeal itself has no endpoint, no field and no staff role (D76 c.4 — `Principal::
    // Staff` is a type no account carries). A mail that pointed a 72-hour deadline at a control
    // that does not exist is the same defect as an input box that always refuses.
    assert!(
        body.contains("not built yet"),
        "the mail states the surface's real state rather than promising one: {body}"
    );
    // **The control for both absences.** They would hold on an empty body and on a mail that
    // dropped the ruled right altogether — which would be a different, quieter wrong. So the same
    // mail must still carry D78's substance.
    assert!(
        body.contains("72 hours") && body.contains("share links to it"),
        "the ruled right and the way to use it today are still stated: {body}"
    );

    let ruled = insert_event(
        &mut conn,
        "escrow.resolved",
        serde_json::json!({
            "slot": slot_id,
            "seller": seller_handle,
            "buyer": buyer_id,
            "charged_minor": 7_350,
            "currency": "USD",
            "outcome": "refunded",
            "slot_window": window,
        }),
    )
    .await;
    drain_until_done(&mut conn, &ruled).await;

    assert_eq!(
        mail_count(&mut conn, &seller_email).await,
        2,
        "the seller is told it opened and how it was ruled"
    );
    assert_eq!(
        mail_count(&mut conn, &buyer_email).await,
        1,
        "the buyer is told the ruling only — they are the one who opened it"
    );
    let (ruled_subject, buyer_body) = one_mail(&mut conn, &buyer_email).await;
    assert!(
        ruled_subject.contains(hours) && buyer_body.contains(hours),
        "{ruled_subject} / {buyer_body}"
    );
    // 🛑 The rule, not a phrase: this ruling carried no `movement_key`, so the rail has been asked
    // nothing and the mail may claim NOTHING about where the money is. The words are the ones
    // `MoneyPosition::line` and `counterparty_refund_line` use for an arrival, so this assertion
    // cannot be satisfied by copy that invented its own.
    //
    // It replaces `!contains("has been refunded")` — an absence keyed on a phrase the copy has
    // never used, which no change to the product could ever have made fail.
    for claim in ["is on its way", "has reached"] {
        assert!(
            !buyer_body.contains(claim),
            "a ruling with no rail fact behind it claims `{claim}`: {buyer_body}"
        );
    }
    assert!(
        buyer_body.contains("owed back to you") && buyer_body.contains("$73.50"),
        "it states the obligation and the full charge instead: {buyer_body}"
    );
}

/// **The control for the absence above**, and the guard against a mail that states a money
/// outcome from the verdict alone.
///
/// The same lane, the same template, one difference: a `movement_key` whose `ever_now_rail_call` row
/// says the rail settled the refund. If it still refuses to claim an arrival, the assertion above
/// is passing on copy nobody can move rather than on a rule.
///
/// It also pins the half that was wrong twice over: the two sides read DIFFERENT sentences. The
/// seller of a refused booking must never be told "your refund has reached the card you paid
/// with", and the copy this replaces told both of them, from a hard-coded string, that "the
/// payment is released to the seller on the ordinary schedule" — an arrival, on the strength of
/// nothing, in the same breath as "the ruling itself moves no money".
#[tokio::test]
async fn an_upheld_ruling_reads_the_rail_and_words_it_per_side() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let seller_email = format!("{}@example.test", unique("ruled-seller"));
    let buyer_email = format!("{}@example.test", unique("ruled-buyer"));
    let seller_handle = unique("ruledseller");
    insert_account(&mut conn, &seller_email, Some(&seller_handle)).await;
    let buyer_id = insert_account(&mut conn, &buyer_email, None).await;

    let movement_key = format!("money.refund_committed|auction:{}", unique("ruling"));
    insert_rail_call(
        &mut conn,
        &movement_key,
        "succeeded",
        Some("refund_settled"),
    )
    .await;

    let ruled = insert_event(
        &mut conn,
        "escrow.resolved",
        serde_json::json!({
            "slot": unique("ruled-slot"),
            "seller": seller_handle,
            "buyer": buyer_id,
            "charged_minor": 7_350,
            "currency": "USD",
            "outcome": "refunded",
            "movement_key": movement_key,
        }),
    )
    .await;
    drain_until_done(&mut conn, &ruled).await;

    let (_, buyer_body) = one_mail(&mut conn, &buyer_email).await;
    assert!(
        buyer_body.contains("Your refund of $73.50 has reached the card you paid with"),
        "the buyer's own card, from the rail row: {buyer_body}"
    );

    let (_, seller_body) = one_mail(&mut conn, &seller_email).await;
    assert!(
        seller_body.contains("The refund of $73.50 has reached the buyer's card"),
        "the seller reads the same fact about somebody else's card: {seller_body}"
    );
    assert!(
        !seller_body.contains("the card you paid with"),
        "and is never told the refund is theirs: {seller_body}"
    );
}

/// Hours paid out as they are used come back without the part the seller was already sent, so both
/// mails name what goes back and never what was charged.
#[tokio::test]
async fn an_upheld_ruling_on_used_hours_names_the_part_that_goes_back() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let seller_email = format!("{}@example.test", unique("part-seller"));
    let buyer_email = format!("{}@example.test", unique("part-buyer"));
    let seller_handle = unique("partseller");
    insert_account(&mut conn, &seller_email, Some(&seller_handle)).await;
    let buyer_id = insert_account(&mut conn, &buyer_email, None).await;
    let ruled = insert_event(
        &mut conn,
        "escrow.resolved",
        serde_json::json!({
            "slot": unique("part-slot"),
            "seller": seller_handle,
            "buyer": buyer_id,
            "charged_minor": 30_450,
            "refunded_minor": 24_360,
            "currency": "USD",
            "outcome": "refunded",
        }),
    )
    .await;
    drain_until_done(&mut conn, &ruled).await;

    for email in [&buyer_email, &seller_email] {
        let (_, body) = one_mail(&mut conn, email).await;
        assert!(body.contains("$243.60"), "{body}");
        assert!(!body.contains("$304.50"), "{body}");
    }
}

/// A refusal that did NOT stand states the absence of a refund — and no position at all.
///
/// There is no movement on this branch, so there is nothing to look up and nothing may be claimed.
/// The two sides still differ: the seller is told nothing is refunded to their buyer, the buyer is
/// told nothing further will be taken.
#[tokio::test]
async fn a_dismissed_ruling_claims_no_movement_on_either_side() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let seller_email = format!("{}@example.test", unique("kept-seller"));
    let buyer_email = format!("{}@example.test", unique("kept-buyer"));
    let seller_handle = unique("keptseller");
    let slot_id = unique("kept-slot");
    insert_account(&mut conn, &seller_email, Some(&seller_handle)).await;
    let buyer_id = insert_account(&mut conn, &buyer_email, None).await;

    let ruled = insert_event(
        &mut conn,
        "escrow.resolved",
        serde_json::json!({
            "slot": slot_id,
            "seller": seller_handle,
            "buyer": buyer_id,
            "charged_minor": 7_350,
            "currency": "USD",
            "outcome": "released",
        }),
    )
    .await;
    drain_until_done(&mut conn, &ruled).await;

    let (_, seller_body) = one_mail(&mut conn, &seller_email).await;
    let (_, buyer_body) = one_mail(&mut conn, &buyer_email).await;
    for body in [&seller_body, &buyer_body] {
        for claim in ["is on its way", "has reached", "released to the seller"] {
            assert!(
                !body.contains(claim),
                "a dismissed refusal moves nothing it may announce, yet claims `{claim}`: {body}"
            );
        }
        // The control: both mails DO render — the absences above are a choice, not an empty body.
        assert!(
            body.contains("$73.50"),
            "the sum that was paid is named: {body}"
        );
        assert!(body.contains("did not stand"), "{body}");
        // An event queued before its payload carried the hours still names the booking.
        assert!(body.contains(&slot_id), "{body}");
    }
    assert!(
        seller_body.contains("Nothing is refunded to the buyer"),
        "the seller's side: {seller_body}"
    );
    assert!(
        buyer_body.contains("nothing further will be taken from you"),
        "the buyer's side: {buyer_body}"
    );
}

/// The relay (D86 §2): one party writes, the other is mailed, and the text is not in the event.
#[tokio::test]
async fn a_relay_message_reaches_the_counterparty_and_its_text_stays_out_of_the_outbox() {
    use ever_now_plugin_notify::relay::{self, Party, Side};

    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let seller_email = format!("{}@example.test", unique("relay-seller"));
    let buyer_email = format!("{}@example.test", unique("relay-buyer"));
    let seller_id = insert_account(&mut conn, &seller_email, Some(&unique("relayseller"))).await;
    let buyer_id = insert_account(&mut conn, &buyer_email, None).await;

    let party = Party {
        slot_id: unique("relay-slot"),
        account_id: seller_id,
        side: Side::Seller,
        counterparty: Some(buyer_id),
        settled: true,
        window: BLOCK,
        pool_minutes: None,
    };
    let secret = "the video link for our hour is in my calendar invite";
    let sent = relay::send(&mut conn, &party, secret, time::OffsetDateTime::now_utc())
        .await
        .expect("send")
        .expect("a settled sale accepts a message");

    // The event NAMES the message; it does not carry it. One party's words to another are not a
    // public fact, and the outbox is read by the realtime dispatcher too.
    let carried: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ever_now_outbox WHERE event_type = $1 AND data::text LIKE $2",
    )
    .bind(relay::RELAY_MESSAGE)
    .bind(format!("%{secret}%"))
    .fetch_one(&mut *conn)
    .await
    .expect("count");
    assert_eq!(carried, 0, "the body must not be in the outbox payload");

    let event: String = sqlx::query_scalar(
        "SELECT id FROM ever_now_outbox WHERE event_type = $1 AND data->>'message_id' = $2",
    )
    .bind(relay::RELAY_MESSAGE)
    .bind(&sent.id)
    .fetch_one(&mut *conn)
    .await
    .expect("the send published an event");
    drain_until_done(&mut conn, &event).await;

    let (subject, body) = one_mail(&mut conn, &buyer_email).await;
    assert!(subject.contains("Message from the seller"), "{subject}");
    assert!(
        subject.contains("2026-09-01 15:00–16:00 UTC") && !body.contains(&party.slot_id),
        "the booking is named by its hours: {subject} / {body}"
    );
    // **The control for the outbox assertion.** `LIKE '%secret%'` returning 0 would also be true
    // if the send had written nothing at all, or if the words never existed. The mail proves the
    // text exists and was fetched from the ROW — the only path by which it could reach a reader.
    assert!(
        body.contains(secret),
        "the mail carries the words that were written: {body}"
    );
    assert_eq!(
        mail_count(&mut conn, &seller_email).await,
        0,
        "the sender is not mailed their own message"
    );
}

/// A relay refuses before settlement, and the refusal is an answer rather than a fault (D86).
#[tokio::test]
async fn a_relay_refuses_an_unsettled_sale_and_says_why() {
    use ever_now_plugin_notify::relay::{self, Party, RelayRefusal, Side};

    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let buyer_id = insert_account(
        &mut conn,
        &format!("{}@example.test", unique("unsettled-buyer")),
        None,
    )
    .await;
    let seller_id = insert_account(
        &mut conn,
        &format!("{}@example.test", unique("unsettled-seller")),
        Some(&unique("unsettledseller")),
    )
    .await;
    let mut party = Party {
        slot_id: unique("unsettled-slot"),
        account_id: seller_id,
        side: Side::Seller,
        counterparty: Some(buyer_id),
        settled: false,
        window: BLOCK,
        pool_minutes: None,
    };

    let refused = relay::send(&mut conn, &party, "hello?", time::OffsetDateTime::now_utc())
        .await
        .expect("no fault")
        .expect_err("an unsettled sale has no thread");
    assert_eq!(refused, RelayRefusal::NotSettled);
    let stored: i64 =
        sqlx::query_scalar("SELECT count(*) FROM p_notify.relay_message WHERE slot_id = $1")
            .bind(&party.slot_id)
            .fetch_one(&mut *conn)
            .await
            .expect("count");
    assert_eq!(stored, 0, "nothing is written for a refused message");

    // **The control.** The count above is 0 for a slot nobody ever wrote to, which is every slot.
    // Settling the same party and re-sending the identical message must store one — otherwise the
    // refusal proved nothing about the gate and everything about an empty table.
    party.settled = true;
    relay::send(&mut conn, &party, "hello?", time::OffsetDateTime::now_utc())
        .await
        .expect("no fault")
        .expect("a settled sale accepts it");
    let stored: i64 =
        sqlx::query_scalar("SELECT count(*) FROM p_notify.relay_message WHERE slot_id = $1")
            .bind(&party.slot_id)
            .fetch_one(&mut *conn)
            .await
            .expect("count");
    assert_eq!(stored, 1, "the identical message lands once settled");
}

/// The relay is rate limited per SENDER, and the limit is a refusal rather than a fault.
///
/// D86 consequence 5 makes the relay the auditable channel for anything dispute-related, which
/// is exactly why it needs an abuse control: a seller who can press a buyer about a refusal can
/// press them twenty times an hour, and the thread a dispute is reviewed against should not be a
/// wall of one party shouting. The cap is counted INSIDE the writing transaction, so two
/// concurrent sends cannot both read a budget of one and both spend it.
#[tokio::test]
async fn a_relay_sender_past_the_hourly_limit_is_refused_and_writes_nothing() {
    use ever_now_plugin_notify::relay::{self, Party, RATE_LIMIT, RelayRefusal, Side};

    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let buyer_id = insert_account(
        &mut conn,
        &format!("{}@example.test", unique("limit-buyer")),
        None,
    )
    .await;
    let seller_id = insert_account(
        &mut conn,
        &format!("{}@example.test", unique("limit-seller")),
        Some(&unique("limitseller")),
    )
    .await;
    let party = Party {
        slot_id: unique("limit-slot"),
        account_id: seller_id,
        side: Side::Seller,
        counterparty: Some(buyer_id),
        settled: true,
        window: BLOCK,
        pool_minutes: None,
    };

    // 🛑 The NUMBER, not only the mechanism. Everything below drives its loop and its count from
    // `RATE_LIMIT`, so it is invariant under the constant: dropping the cap to 3 — a 6.7×
    // tightening that would cut a real conversation off mid-refusal — left this whole crate green.
    // A rate limit's value is a product decision, so it is pinned here where changing it is a
    // visible diff rather than a silent one.
    assert_eq!(
        RATE_LIMIT, 20,
        "the relay's hourly cap is 20 messages per sender; deliberately generous, because a \
         conversation about one booking is a handful of messages and nothing rules a number"
    );
    assert_eq!(
        relay::RATE_WINDOW,
        time::Duration::hours(1),
        "and it is measured over an hour"
    );

    let now = time::OffsetDateTime::now_utc();
    for index in 0..RATE_LIMIT {
        relay::send(&mut conn, &party, &format!("message {index}"), now)
            .await
            .expect("no fault")
            .unwrap_or_else(|refusal| {
                panic!("message {index} of the budget was refused: {refusal:?}")
            });
    }

    // The one past the cap.
    let refused = relay::send(&mut conn, &party, "one too many", now)
        .await
        .expect("a refusal is an answer, not a fault")
        .expect_err("the sender is past the hourly limit");
    assert_eq!(refused, RelayRefusal::RateLimited);
    assert!(
        refused.message().contains(&RATE_LIMIT.to_string()),
        "the refusal tells the person what the limit is: {}",
        refused.message()
    );

    let stored: i64 =
        sqlx::query_scalar("SELECT count(*) FROM p_notify.relay_message WHERE slot_id = $1")
            .bind(&party.slot_id)
            .fetch_one(&mut *conn)
            .await
            .expect("count");
    // **The control, both directions at once.** The budget landed in full — so the cap is not a
    // gate that refuses everything — and the refused message wrote NOTHING, so it is not a
    // sentence shown beside a row that was stored anyway.
    assert_eq!(
        stored, RATE_LIMIT,
        "exactly the budget is stored: no more, and no fewer"
    );

    // A DIFFERENT sender is unaffected: the limit is per person, not per slot or per product.
    let other = Party {
        account_id: insert_account(
            &mut conn,
            &format!("{}@example.test", unique("limit-other")),
            Some(&unique("limitother")),
        )
        .await,
        ..party
    };
    relay::send(&mut conn, &other, "unaffected", now)
        .await
        .expect("no fault")
        .expect("a different sender has their own budget");
}

/// N10 — the block ended, and both parties are told, with the deadline that matters.
///
/// # What this is really holding
///
/// D79 gives the buyer a window to say the time was not given, and silence inside it pays the
/// seller. Under an eight-hour block that window is two hours. Without this entry it is stated
/// once at checkout and then nowhere — the only other surface carrying the deadline is the
/// dashboard, which the buyer has to think to open inside those two hours.
///
/// So the assertion that matters is not "a mail was sent": it is that the mail carries **the
/// deadline**, as the exact instant the rest of the product publishes, and names the window the
/// buyer actually bought.
#[tokio::test]
async fn a_block_that_ends_tells_both_sides_when_the_window_closes() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let buyer_email = format!("{}@example.test", unique("endbuyer"));
    let seller_email = format!("{}@example.test", unique("endseller"));
    let seller_handle = unique("ended");
    let buyer_id = insert_account(&mut conn, &buyer_email, None).await;
    insert_account(&mut conn, &seller_email, Some(&seller_handle)).await;

    let event = insert_event(
        &mut conn,
        "time.slot_ended",
        serde_json::json!({
            "sale": unique("ended-capture"),
            "seller": seller_handle,
            "buyer": buyer_id,
            "charged_minor": 6_300,
            "currency": "USD",
            "escrow": true,
            "slot": { "start": "2026-09-01T15:00:00Z", "end": "2026-09-01T16:00:00Z" },
            "refusal_closes": "2026-09-01T18:00:00Z",
        }),
    )
    .await;
    drain_until_done(&mut conn, &event).await;

    assert_eq!(
        mail_count(&mut conn, &buyer_email).await,
        1,
        "the buyer is told their window is open"
    );
    assert_eq!(
        mail_count(&mut conn, &seller_email).await,
        1,
        "the seller is told the block is done"
    );

    let row = sqlx::query("SELECT subject, body FROM mail_outbox WHERE to_email = $1")
        .bind(&buyer_email)
        .fetch_one(&mut *conn)
        .await
        .expect("the buyer's mail");
    let body: String = row.try_get("body").expect("body");

    // 🔑 The deadline, as a person reads it. Without this the mail is a notification that
    // something happened and not the thing D79 needs it to be.
    assert!(
        body.contains("2026-09-01 18:00 UTC"),
        "the buyer's mail must carry the instant their right to refuse closes: {body}"
    );
    let sellers: String = sqlx::query_scalar("SELECT body FROM mail_outbox WHERE to_email = $1")
        .bind(&seller_email)
        .fetch_one(&mut *conn)
        .await
        .expect("the seller's mail");
    assert!(sellers.contains("2026-09-01 18:00 UTC"), "{sellers}");
    // And the window they actually bought, both ends — "your slot" is useless to a reader with
    // several.
    assert!(
        body.contains("2026-09-01 15:00–16:00 UTC"),
        "the mail must name the exact block: {body}"
    );
    // It asks whether the time was GIVEN, never whether it was good (D40).
    assert!(
        body.contains("given"),
        "the question is whether the time was given: {body}"
    );
    // 🛑 And it must NOT promise the money comes back by itself. `REFUSAL_REFUND_IS_AUTOMATIC` is
    // false in this build, and a mail that said otherwise would come apart from that flag.
    assert!(
        !body.contains("refunded automatically") && !body.contains("automatic refund"),
        "the mail must not promise an automatic refund: {body}"
    );

    // Told exactly once: a second pass re-reads nothing.
    notify_pass(&mut conn, "http://web.test", 500)
        .await
        .expect("a second pass");
    assert_eq!(mail_count(&mut conn, &buyer_email).await, 1);
    assert_eq!(mail_count(&mut conn, &seller_email).await, 1);
}

/// Without the deadline there is no mail at all — silence beats a vaguer sentence about a right.
#[tokio::test]
async fn a_block_end_with_no_deadline_mails_nobody() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let buyer_email = format!("{}@example.test", unique("nodl"));
    let seller_email = format!("{}@example.test", unique("nodlsell"));
    let seller_handle = unique("nodeadline");
    let buyer_id = insert_account(&mut conn, &buyer_email, None).await;
    insert_account(&mut conn, &seller_email, Some(&seller_handle)).await;

    let payload = |closes: Option<&str>| {
        let mut data = serde_json::json!({
            "sale": unique("nodl-capture"),
            "seller": seller_handle,
            "buyer": buyer_id,
            "charged_minor": 6_300,
            "currency": "USD",
            "escrow": true,
            "slot": { "start": "2026-09-01T15:00:00Z", "end": "2026-09-01T16:00:00Z" },
        });
        if let Some(closes) = closes {
            data["refusal_closes"] = serde_json::Value::String(closes.to_owned());
        }
        data
    };

    let event = insert_event(&mut conn, "time.slot_ended", payload(None)).await;
    drain_until_done(&mut conn, &event).await;
    assert_eq!(
        mail_count(&mut conn, &buyer_email).await,
        0,
        "a mail about a deadline it cannot state is worse than none"
    );

    // 🔑 THE CONTROL. The same accounts, the same shape, WITH the deadline — so the zero above is
    // about the missing field and not about the fixture never being able to mail anyone.
    let event = insert_event(
        &mut conn,
        "time.slot_ended",
        payload(Some("2026-09-01T18:00:00Z")),
    )
    .await;
    drain_until_done(&mut conn, &event).await;
    assert_eq!(
        mail_count(&mut conn, &buyer_email).await,
        1,
        "with the deadline present the very same fixture does mail the buyer"
    );
}

/// The `time.slot_cancelled` body the engine publishes, for one pair of accounts.
fn cancellation(seller: &str, buyer: &str, slot: &str, why: &str, key: &str) -> serde_json::Value {
    serde_json::json!({
        "schema_version": 2,
        "slot": slot,
        "slot_id": slot,
        "seller": seller,
        "buyer": buyer,
        "charged_minor": 6_300,
        "currency": "USD",
        "outcome": "cancelled",
        "why": why,
        "movement_key": key,
        "slot_window": { "start": "2026-09-01T15:00:00Z", "end": "2026-09-01T16:00:00Z" },
    })
}

/// Hours that are used over weeks are named by how many they are in every mail about their sale, and the
/// weeks they can be used in are never called a slot.
#[tokio::test]
async fn a_sale_of_hours_is_named_by_its_hours_in_every_mail_about_it() {
    use ever_now_plugin_notify::relay::{self, Party, Side};
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let buyer_email = format!("{}@example.test", unique("namedbuyer"));
    let seller_email = format!("{}@example.test", unique("namedseller"));
    let seller = unique("named");
    let slot = unique("named-hours");
    let buyer = insert_account(&mut conn, &buyer_email, None).await;
    let seller_id = insert_account(&mut conn, &seller_email, Some(&seller)).await;
    let weeks =
        serde_json::json!({ "start": "2026-09-01T15:00:00Z", "end": "2026-11-30T15:00:00Z" });

    let of_hours = |outcome: &str| {
        let mut data = cancellation(&seller, &buyer, &slot, "buyer_cancelled", "none");
        data["slot_window"] = weeks.clone();
        data["pool_minutes"] = 600.into();
        data["outcome"] = outcome.into();
        data
    };
    for (kind, outcome) in [
        ("escrow.disputed", "disputed"),
        ("escrow.resolved", "released"),
        ("time.slot_cancelled", "cancelled"),
    ] {
        let event = insert_event(&mut conn, kind, of_hours(outcome)).await;
        drain_until_done(&mut conn, &event).await;
    }
    let party = Party {
        slot_id: slot.clone(),
        account_id: buyer.clone(),
        side: Side::Buyer,
        counterparty: Some(seller_id),
        settled: true,
        window: (
            time::macros::datetime!(2026-09-01 15:00 UTC),
            time::macros::datetime!(2026-11-30 15:00 UTC),
        ),
        pool_minutes: Some(600),
    };
    relay::send(
        &mut conn,
        &party,
        "Shall we start on Monday?",
        time::OffsetDateTime::now_utc(),
    )
    .await
    .expect("no fault")
    .expect("a message");
    let event: String = sqlx::query_scalar(
        "SELECT id FROM ever_now_outbox WHERE event_type = $1 AND data->>'slot' = $2",
    )
    .bind(relay::RELAY_MESSAGE)
    .bind(&slot)
    .fetch_one(&mut *conn)
    .await
    .expect("the message's event");
    drain_until_done(&mut conn, &event).await;

    let mails: Vec<(String, String)> = sqlx::query_as(
        "SELECT subject, body FROM mail_outbox WHERE to_email = ANY($1) ORDER BY id",
    )
    .bind(vec![buyer_email, seller_email])
    .fetch_all(&mut *conn)
    .await
    .expect("the mails");
    // The refusal and the message go to the seller alone, the decision and the cancellation to both.
    assert_eq!(mails.len(), 6, "{mails:?}");
    for (subject, body) in &mails {
        assert!(subject.contains("10 hours"), "{subject}");
        assert!(!subject.contains("2026-"), "{subject}");
        assert!(body.contains("10 hours"), "{body}");
        assert!(!body.contains("slot"), "{body}");
        assert!(!body.contains("refusal window"), "{body}");
        assert!(!body.contains("cannot move money"), "{body}");
    }
    assert!(
        mails
            .iter()
            .any(|(_, body)| body.contains("about the booking of 10 hours:")),
        "{mails:?}"
    );
    let dated = mails
        .iter()
        .filter(|(_, body)| body.contains("The booking: 10 hours, to use 2026-09-01 15:00"))
        .count();
    assert_eq!(dated, 5, "{mails:?}");
}

/// N11 — the buyer cancels a booked hour: both sides are told which hour, and each reads the
/// refund's own position in their own words, never an arrival the rail has not reported.
#[tokio::test]
async fn a_cancelled_hour_tells_both_sides_which_hour_and_where_the_refund_is() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let buyer_email = format!("{}@example.test", unique("offbuyer"));
    let seller_email = format!("{}@example.test", unique("offseller"));
    let seller = unique("calledoff");
    let slot = unique("off-slot");
    let buyer = insert_account(&mut conn, &buyer_email, None).await;
    insert_account(&mut conn, &seller_email, Some(&seller)).await;
    let key = format!("money.refund_committed|auction:{slot}:buyer-cancel-refund");

    let event = insert_event(
        &mut conn,
        "time.slot_cancelled",
        cancellation(&seller, &buyer, &slot, "buyer_cancelled", &key),
    )
    .await;
    drain_until_done(&mut conn, &event).await;

    let (buyer_subject, buyer_body) = one_mail(&mut conn, &buyer_email).await;
    let (seller_subject, seller_body) = one_mail(&mut conn, &seller_email).await;
    for text in [&buyer_subject, &buyer_body, &seller_subject, &seller_body] {
        assert!(text.contains("2026-09-01 15:00–16:00 UTC"), "{text}");
        assert!(
            !text.contains(&slot),
            "a raw slot id reached a reader: {text}"
        );
    }
    assert!(
        buyer_body.contains("You were charged $63.00")
            && buyer_body.contains("The refund has not been sent yet."),
        "{buyer_body}"
    );
    assert!(
        seller_body.contains("do not need to keep the time"),
        "{seller_body}"
    );
    assert!(
        seller_body.contains("The buyer is owed the full $63.00"),
        "{seller_body}"
    );

    // The same fact carried by a second outbox row tells nobody twice.
    let again = insert_event(
        &mut conn,
        "time.slot_cancelled",
        cancellation(&seller, &buyer, &slot, "buyer_cancelled", &key),
    )
    .await;
    drain_until_done(&mut conn, &again).await;
    assert_eq!(mail_count(&mut conn, &buyer_email).await, 1);
    assert_eq!(mail_count(&mut conn, &seller_email).await, 1);
}

/// N11 — the payment was declined: no refund exists, so this is the only mail either side gets, and
/// it speaks of no refund.
#[tokio::test]
async fn a_declined_payment_tells_both_sides_and_promises_no_refund() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let buyer_email = format!("{}@example.test", unique("decbuyer"));
    let seller_email = format!("{}@example.test", unique("decseller"));
    let seller = unique("declined");
    let slot = unique("dec-slot");
    let buyer = insert_account(&mut conn, &buyer_email, None).await;
    insert_account(&mut conn, &seller_email, Some(&seller)).await;

    let event = insert_event(
        &mut conn,
        "time.slot_cancelled",
        cancellation(
            &seller,
            &buyer,
            &slot,
            "capture_declined",
            "money.captured|auction:bid:k:capture",
        ),
    )
    .await;
    drain_until_done(&mut conn, &event).await;

    let (_, buyer_body) = one_mail(&mut conn, &buyer_email).await;
    let (_, seller_body) = one_mail(&mut conn, &seller_email).await;
    assert!(
        buyer_body.contains("Your payment of $63.00 did not go through"),
        "{buyer_body}"
    );
    assert!(
        seller_body.contains("The buyer's payment of $63.00 did not go through"),
        "{seller_body}"
    );
    for body in [&buyer_body, &seller_body] {
        assert!(body.contains("2026-09-01 15:00–16:00 UTC"), "{body}");
        assert!(!body.to_lowercase().contains("refund"), "{body}");
    }
}

/// The seller calls a paid trial off: the applicant reads which hour and that the fee comes back, and
/// neither side is told that the buyer did it.
#[tokio::test]
async fn a_trial_the_seller_cancelled_tells_both_sides_who_did_it() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let buyer_email = format!("{}@example.test", unique("trialoff"));
    let seller_email = format!("{}@example.test", unique("trialoffseller"));
    let seller = unique("calledtrial");
    let slot = unique("trial-slot");
    let buyer = insert_account(&mut conn, &buyer_email, None).await;
    insert_account(&mut conn, &seller_email, Some(&seller)).await;
    let key = format!("money.refund_committed|auction:{slot}:seller-cancel-refund");

    let fact = cancellation(&seller, &buyer, &slot, "seller_cancelled", &key);
    let event = insert_event(&mut conn, "time.slot_cancelled", fact).await;
    drain_until_done(&mut conn, &event).await;

    let (subject, buyer_body) = one_mail(&mut conn, &buyer_email).await;
    assert!(
        subject.starts_with(&format!("{seller} cancelled your trial: 2026-09-01 15:00")),
        "{subject}"
    );
    let (_, seller_body) = one_mail(&mut conn, &seller_email).await;
    assert!(
        seller_body.contains("You cancelled this trial"),
        "{seller_body}"
    );
    for body in [&buyer_body, &seller_body] {
        assert!(body.contains("$63.00"), "{body}");
        assert!(!body.contains("The buyer cancelled"), "{body}");
    }
}

/// A body that cannot name the hour, or gives a reason this build does not know, mails nobody.
#[tokio::test]
async fn a_cancellation_that_cannot_be_explained_mails_nobody() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let buyer_email = format!("{}@example.test", unique("vague"));
    let seller = unique("vagueseller");
    let buyer = insert_account(&mut conn, &buyer_email, None).await;
    let known = cancellation(
        &seller,
        &buyer,
        &unique("vague-slot"),
        "buyer_cancelled",
        "k",
    );

    let mut no_window = known.clone();
    no_window
        .as_object_mut()
        .expect("an object")
        .remove("slot_window");
    let mut unknown_why = known.clone();
    unknown_why["why"] = serde_json::json!("a_reason_from_a_later_version");
    for data in [no_window, unknown_why] {
        let event = insert_event(&mut conn, "time.slot_cancelled", data).await;
        drain_until_done(&mut conn, &event).await;
        assert_eq!(mail_count(&mut conn, &buyer_email).await, 0);
    }

    // The control: the same body, whole, does reach the same buyer.
    let event = insert_event(&mut conn, "time.slot_cancelled", known).await;
    drain_until_done(&mut conn, &event).await;
    assert_eq!(mail_count(&mut conn, &buyer_email).await, 1);
}

/// A trial's sale tells both sides in its own words, and its end tells nobody: there is no window to
/// refuse it in (spec 040), and the window is all the ended mail is about.
#[tokio::test]
async fn a_trial_is_told_as_a_trial_and_its_end_offers_no_refusal() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let buyer_email = format!("{}@example.test", unique("applicant"));
    let seller_email = format!("{}@example.test", unique("trialseller"));
    let seller_handle = unique("trial");
    let buyer_id = insert_account(&mut conn, &buyer_email, None).await;
    insert_account(&mut conn, &seller_email, Some(&seller_handle)).await;
    let sale = unique("trial-capture");
    let fact = |trial: serde_json::Value| {
        serde_json::json!({
            "sale": sale,
            "trial_application_id": trial,
            "seller": seller_handle,
            "buyer": buyer_id,
            "amount_minor": 9_900,
            "charged_minor": 9_900,
            "currency": "USD",
            "escrow": false,
            "slot": { "start": "2026-09-01T15:00:00Z", "end": "2026-09-01T16:00:00Z" },
            "refusal_closes": "2026-09-01T16:00:00Z",
        })
    };

    let event = insert_event(&mut conn, "time.slot_won", fact("01JTRIAL".into())).await;
    drain_until_done(&mut conn, &event).await;
    for (email, says) in [
        (&buyer_email, "is booked"),
        (&seller_email, "All of the fee is yours"),
    ] {
        let (subject, body): (String, String) =
            sqlx::query_as("SELECT subject, body FROM mail_outbox WHERE to_email = $1")
                .bind(email)
                .fetch_one(&mut *conn)
                .await
                .expect("one mail");
        assert!(
            format!("{subject}\n{body}").contains(says),
            "{subject}: {body}"
        );
        assert!(body.contains("$99.00"), "{body}");
        assert!(
            !body.contains("bid") && !body.contains("inside the window"),
            "a trial has no bid and no window to refuse it in: {body}"
        );
    }

    let event = insert_event(&mut conn, "time.slot_ended", fact("01JTRIAL".into())).await;
    drain_until_done(&mut conn, &event).await;
    assert_eq!(mail_count(&mut conn, &buyer_email).await, 1);
    assert_eq!(mail_count(&mut conn, &seller_email).await, 1);

    // The control: the same end of an ordinary sale does mail both.
    let event = insert_event(&mut conn, "time.slot_ended", fact(serde_json::Value::Null)).await;
    drain_until_done(&mut conn, &event).await;
    assert_eq!(mail_count(&mut conn, &buyer_email).await, 2);
    assert_eq!(mail_count(&mut conn, &seller_email).await, 2);
}

/// Hours that are used over weeks are told in hours (spec 039): the time they can be used in is not a
/// slot somebody won, and their end asks about the hours that were counted.
#[tokio::test]
async fn hours_bought_for_weeks_are_told_in_hours() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let buyer_email = format!("{}@example.test", unique("hoursbuyer"));
    let seller_email = format!("{}@example.test", unique("hoursseller"));
    let seller = unique("hours");
    let buyer = insert_account(&mut conn, &buyer_email, None).await;
    insert_account(&mut conn, &seller_email, Some(&seller)).await;
    let fact = serde_json::json!({
        "sale": unique("hours-capture"),
        "slot_id": "01JHOURS",
        "seller": seller,
        "buyer": buyer,
        "amount_minor": 29_000,
        "charged_minor": 30_450,
        "currency": "USD",
        "escrow": false,
        "pool_minutes": 600,
        "slot": { "start": "2026-09-01T15:00:00Z", "end": "2026-11-30T15:00:00Z" },
        "refusal_closes": "2026-12-01T15:00:00Z",
    });

    let event = insert_event(&mut conn, "time.slot_won", fact.clone()).await;
    drain_until_done(&mut conn, &event).await;
    let (subject, body) = one_mail(&mut conn, &buyer_email).await;
    assert_eq!(subject, format!("You bought 10 hours of {seller}'s time"));
    assert!(body.contains("for $290.00"), "{body}");
    assert!(body.contains("2026-11-30 15:00 UTC"), "{body}");
    assert!(!body.contains("bid") && !body.contains("slot"), "{body}");
    let (subject, body) = one_mail(&mut conn, &seller_email).await;
    assert_eq!(subject, "You sold 10 hours of your time");
    assert!(body.contains("after they are reported"), "{body}");

    let event = insert_event(&mut conn, "time.slot_ended", fact).await;
    drain_until_done(&mut conn, &event).await;

    let slot = unique("01JHOURS");
    let contact = serde_json::json!({
        "schema_version": 2,
        "slot": slot,
        "slot_id": slot,
        "seller": seller,
        "buyer": buyer,
        "amount_minor": 29_000,
        "currency": "USD",
        "escrow": false,
        "pool_minutes": 600,
        "slot_window": { "start": "2026-09-01T15:00:00Z", "end": "2026-11-30T15:00:00Z" },
    });
    let event = insert_event(&mut conn, "slot.contact_exchange_ready", contact).await;
    drain_until_done(&mut conn, &event).await;
    for (email, subject) in [
        (
            &buyer_email,
            format!("{seller} can now reach you: 10 hours"),
        ),
        (
            &seller_email,
            "Your buyer's contact details: 10 hours".to_owned(),
        ),
    ] {
        let body: String =
            sqlx::query_scalar("SELECT body FROM mail_outbox WHERE to_email = $1 AND subject = $2")
                .bind(email)
                .bind(&subject)
                .fetch_one(&mut *conn)
                .await
                .expect("the mail");
        assert!(
            body.contains("Bought: 10 hours. They can be used: 2026-09-01 15:00"),
            "{body}"
        );
        assert!(!body.contains("slot"), "{body}");
    }

    for (email, says) in [
        (
            &buyer_email,
            "http://web.test/dashboard/hours?purchase=01JHOURS",
        ),
        (
            &seller_email,
            "The money you have not been sent yet follows",
        ),
    ] {
        let bodies: Vec<String> =
            sqlx::query_scalar("SELECT body FROM mail_outbox WHERE to_email = $1")
                .bind(email)
                .fetch_all(&mut *conn)
                .await
                .expect("the mails");
        assert_eq!(bodies.len(), 3, "{bodies:?}");
        assert!(bodies.iter().any(|body| body.contains(says)), "{bodies:?}");
        assert!(bodies.iter().all(|body| !body.contains("block you")));
    }
}

/// A trial whose hours are used over time is told as those hours (spec 040 FR-020): how many, until
/// when, and that nothing is paid for them beyond the fee.
#[tokio::test]
async fn a_trial_of_hours_says_how_many_and_until_when() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let buyer_email = format!("{}@example.test", unique("hourstrier"));
    let seller_email = format!("{}@example.test", unique("hoursgiver"));
    let seller = unique("trialhours");
    let buyer = insert_account(&mut conn, &buyer_email, None).await;
    insert_account(&mut conn, &seller_email, Some(&seller)).await;
    let fact = serde_json::json!({
        "sale": unique("trial-capture"),
        "slot_id": "01JTRIALHOURS",
        "trial_application_id": "01JTRIAL",
        "seller": seller,
        "buyer": buyer,
        "amount_minor": 900,
        "charged_minor": 900,
        "currency": "USD",
        "escrow": false,
        "pool_minutes": 240,
        "slot": { "start": "2026-09-01T15:00:00Z", "end": "2026-10-01T15:00:00Z" },
    });
    let event = insert_event(&mut conn, "time.slot_won", fact).await;
    drain_until_done(&mut conn, &event).await;

    let (subject, body) = one_mail(&mut conn, &buyer_email).await;
    assert_eq!(
        subject,
        format!("Your trial with {seller} is booked: 4 hours")
    );
    assert!(body.contains("2026-10-01 15:00 UTC"), "{body}");
    assert!(body.contains("then expire"), "{body}");
    assert!(
        !body.contains("refundable within"),
        "a trial has no money-back: {body}"
    );
    let (subject, body) = one_mail(&mut conn, &seller_email).await;
    assert_eq!(subject, "Your trial of 4 hours is paid");
    assert!(body.contains("all you are paid for these hours"), "{body}");
}

/// A trial application tells the one who has to act (spec 040): the seller about a request, the
/// applicant about the answer, each once however often the event is carried.
#[tokio::test]
async fn a_trial_application_tells_whoever_has_to_act_next() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let applicant = format!("{}@example.test", unique("ana"));
    let seller_email = format!("{}@example.test", unique("trialdesk"));
    let seller = unique("desk");
    let buyer = insert_account(&mut conn, &applicant, None).await;
    insert_account(&mut conn, &seller_email, Some(&seller)).await;
    let fact = |application: &str| {
        serde_json::json!({
            "application_id": application,
            "seller_handle": seller,
            "workspace_id": null,
            "buyer": buyer,
            "work_email": applicant,
            "what_they_want_to_do": "Port our worker.",
            "hours": 4,
            "valid_days": 30,
            "fee": { "amount_minor": 900, "currency": "USD" },
            "pay_by": "2026-09-03T15:00:00.123456Z",
            "reason": "We are full this month.",
        })
    };
    let first = unique("app");
    let second = unique("app");
    for (event_type, application) in [
        ("trial.applied", &first),
        ("trial.applied", &first),
        ("trial.approved", &first),
        ("trial.declined", &second),
    ] {
        let event = insert_event(&mut conn, event_type, fact(application)).await;
        drain_until_done(&mut conn, &event).await;
    }

    let mails = async |conn: &mut PgConnection, to: &str| -> Vec<(String, String)> {
        sqlx::query_as("SELECT subject, body FROM mail_outbox WHERE to_email = $1 ORDER BY id")
            .bind(to)
            .fetch_all(&mut *conn)
            .await
            .expect("the mails")
    };
    let to_seller = mails(&mut conn, &seller_email).await;
    assert_eq!(to_seller.len(), 1, "one request, one mail: {to_seller:?}");
    let (subject, body) = &to_seller[0];
    assert_eq!(subject, &format!("{applicant} asks you for a trial"));
    assert!(
        body.contains("http://web.test/dashboard?view=sales#trial-requests"),
        "{body}"
    );
    assert!(
        !body.contains("Port our worker"),
        "what a stranger wrote is read on the page: {body}"
    );

    let to_applicant = mails(&mut conn, &applicant).await;
    assert_eq!(to_applicant.len(), 2, "{to_applicant:?}");
    let (subject, body) = &to_applicant[0];
    assert!(subject.contains("2026-09-03 15:00 UTC"), "{subject}");
    assert!(body.contains("$9.00"), "{body}");
    assert!(
        body.contains("4 hours, to use within 30 days of its start"),
        "{body}"
    );
    assert!(
        body.contains(&format!("http://web.test/pay/trial?application={first}")),
        "{body}"
    );
    let (subject, body) = &to_applicant[1];
    assert_eq!(subject, &format!("{seller} declined your trial request"));
    assert!(body.contains("We are full this month."), "{body}");
}

/// N2 — the rank claim tells the person who paid for it.
///
/// # The purchase that mailed nobody
///
/// Every other completed money fact in this product mails its counterparty. The claim — the most
/// common purchase here, captured immediately, explicitly non-refundable, and buying ONE UTC day
/// under D34 — mailed no one. Its only trace was the board, and that trace is gone by the rollover.
///
/// # And the dedupe property that is easy to get wrong
///
/// A top-up is a SECOND PURCHASE, not the same fact told twice. Keyed on the board row — which is
/// the tempting key, because a top-up updates that row rather than adding another — the first
/// claim of the day would mail and every top-up after it would be silently deduped. That is a
/// payer spending again and hearing nothing, which is the silence this entry exists to end.
#[tokio::test]
async fn a_rank_claim_tells_the_payer_what_they_bought() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let email = format!("{}@example.test", unique("claimer"));
    let handle = unique("rankmail");
    insert_account(&mut conn, &email, Some(&handle)).await;

    let event = insert_event(
        &mut conn,
        "rank.claimed",
        serde_json::json!({
            "seller": handle,
            "tag": "marketing",
            "locale": "",
            "market": "human",
            "day": "2026-09-15",
            "amount_minor": 500,
            "total_today_minor": 500,
            "first_claim": true,
            "at": "2026-09-15T09:00:00Z",
        }),
    )
    .await;
    drain_until_done(&mut conn, &event).await;

    assert_eq!(
        mail_count(&mut conn, &email).await,
        1,
        "the payer must be told what their claim bought"
    );
    let row = sqlx::query("SELECT subject, body FROM mail_outbox WHERE to_email = $1")
        .bind(&email)
        .fetch_one(&mut *conn)
        .await
        .expect("the claim mail");
    let subject: String = row.try_get("subject").expect("subject");
    let body: String = row.try_get("body").expect("body");

    assert!(
        subject.contains("marketing"),
        "the subject must name the board bought: {subject}"
    );
    assert!(
        body.contains("$5.00"),
        "the mail must state what was paid: {body}"
    );
    // D34: rank is bought for one UTC day. A purchase that ends in under twenty-four hours and
    // cannot be refunded is precisely the one where "you bought a thing" is not enough.
    assert!(
        body.contains("midnight UTC") && body.contains("does not renew"),
        "the mail must say the placement expires and does not renew: {body}"
    );
    assert!(
        body.contains("not refunded"),
        "a claim is a purchase and not a bid, and the mail must say so: {body}"
    );

    // Told exactly once: a second pass re-reads nothing.
    notify_pass(&mut conn, "http://web.test", 500)
        .await
        .expect("a second pass");
    assert_eq!(mail_count(&mut conn, &email).await, 1);
}

/// 🔑 A top-up is a second purchase and must be told; the SAME fact must not be told twice.
#[tokio::test]
async fn a_top_up_is_a_second_purchase_and_the_same_claim_is_still_told_once() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");

    let email = format!("{}@example.test", unique("topper"));
    let handle = unique("topup");
    insert_account(&mut conn, &email, Some(&handle)).await;

    let claim = |at: &str, amount: i64, total: i64, first: bool| {
        serde_json::json!({
            "seller": handle,
            "tag": "marketing",
            "locale": "",
            "market": "human",
            // The SAME board, the SAME day — which is exactly the case a board-row key would
            // collapse into one mail.
            "day": "2026-09-15",
            "amount_minor": amount,
            "total_today_minor": total,
            "first_claim": first,
            "at": at,
        })
    };

    let first = insert_event(
        &mut conn,
        "rank.claimed",
        claim("2026-09-15T09:00:00Z", 500, 500, true),
    )
    .await;
    drain_until_done(&mut conn, &first).await;
    assert_eq!(mail_count(&mut conn, &email).await, 1);

    // The top-up: same board, same day, a different instant and more money.
    let second = insert_event(
        &mut conn,
        "rank.claimed",
        claim("2026-09-15T14:30:00Z", 2_000, 2_500, false),
    )
    .await;
    drain_until_done(&mut conn, &second).await;
    assert_eq!(
        mail_count(&mut conn, &email).await,
        2,
        "a top-up is more money taken and must be told — a board-row dedupe key would have \
         silently swallowed this one"
    );

    // …and the top-up's copy states the DAY'S TOTAL, because that is the figure the board ranks by
    // (D95 Q16), not the amount just added.
    let bodies: Vec<String> =
        sqlx::query_scalar("SELECT body FROM mail_outbox WHERE to_email = $1")
            .bind(&email)
            .fetch_all(&mut *conn)
            .await
            .expect("both mails");
    assert!(
        bodies.iter().any(|body| body.contains("$25.00")),
        "the top-up must state the day's total, which is what the board ranks by: {bodies:?}"
    );

    // 🔑 THE CONTROL for the count above. The SAME committed fact, delivered again, must NOT
    // produce a third mail — otherwise "two mails" proves only that this lane mails on every pass.
    let repeat = insert_event(
        &mut conn,
        "rank.claimed",
        claim("2026-09-15T14:30:00Z", 2_000, 2_500, false),
    )
    .await;
    drain_until_done(&mut conn, &repeat).await;
    assert_eq!(
        mail_count(&mut conn, &email).await,
        2,
        "one fact re-emitted into the outbox must not tell the payer twice (019 FR-004)"
    );
}
