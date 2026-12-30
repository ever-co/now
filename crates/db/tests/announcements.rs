// SPDX-License-Identifier: Apache-2.0
//! What a process hears when any dispatcher marks rows, against real Postgres.
//!
//! The listener is the one piece of the real-time chain that can fail silently: a notification sent
//! while it is disconnected is simply gone. So besides "it hears what was marked", these tests
//! prove it says so whenever it cannot vouch for that — a dropped connection, a silence longer than
//! its limit — and that a heartbeat keeps a quiet but healthy listener from being mistaken for a
//! deaf one.
//!
//! The tests share one channel and one database, and the silence tests need the channel quiet (and
//! one of them locks the outbox), so they take turns (`ONE_AT_A_TIME`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::time::Duration;

use ever_now_core::ports::PendingEvent;
use ever_now_core::{Announcement, Announcements};
use ever_now_db::{
    ANNOUNCE_CHUNK, ListenSettings, OutboxWriter, PgAnnouncements, apply, connect,
    core_migration_set,
};
use serde_json::json;
use sqlx::{Acquire, PgPool};
use ulid::Ulid;

static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — silently skipping these would make a green run \
             meaningless"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 8)
        .await
        .expect("DATABASE_URL is set but unreachable");
    apply(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    Some(pool)
}

fn unique(prefix: &str) -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("test:{prefix}:{nanos}-{seq}")
}

/// No heartbeat, so nothing reaches the listener that the test did not cause.
fn quiet(name: &str) -> ListenSettings {
    ListenSettings {
        application_name: name.to_owned(),
        heartbeat: None,
        silence: Duration::from_secs(60),
        timeout: Duration::from_secs(5),
        fetch_deadline: Duration::from_secs(10),
        retry: Duration::from_millis(100),
    }
}

/// Commits `n` events on a fresh topic and returns their ids.
async fn commit(pool: &PgPool, n: usize) -> Vec<Ulid> {
    let topic = unique("announce");
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let mut ids = Vec::with_capacity(n);
    for i in 0..n {
        let row = OutboxWriter::append(
            &mut tx,
            &PendingEvent::new(topic.clone(), "x", json!({ "n": i })),
        )
        .await
        .expect("append");
        ids.push(row.id);
    }
    tx.commit().await.expect("commit");
    ids.sort();
    ids
}

async fn mark(pool: &PgPool, ids: &[Ulid]) -> u64 {
    let mut conn = pool.acquire().await.expect("connection");
    OutboxWriter::mark_dispatched(&mut conn, ids)
        .await
        .expect("mark")
}

async fn next(feed: &mut PgAnnouncements) -> Announcement {
    tokio::time::timeout(Duration::from_secs(10), feed.next())
        .await
        .expect("an announcement arrives")
        .expect("next")
}

fn ids_of(announcement: &Announcement) -> Vec<Ulid> {
    match announcement {
        Announcement::Dispatched(events) => events.iter().map(|event| event.id).collect(),
        other => panic!("expected rows, got {other:?}"),
    }
}

/// The marking is heard with the rows it marked, whole — and marking them again announces nothing.
#[tokio::test]
async fn a_marking_is_heard_with_the_rows_it_marked() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let Some(pool) = pool().await else { return };
    let mut feed = PgAnnouncements::connect(pool.clone(), quiet(&unique("heard")))
        .await
        .expect("listen");

    let ids = commit(&pool, 3).await;
    assert_eq!(mark(&pool, &ids).await, 3);
    let heard = next(&mut feed).await;
    assert_eq!(ids_of(&heard), ids);
    if let Announcement::Dispatched(mut events) = heard {
        // IDs generated in the same millisecond can sort differently from insertion order.
        // The fresh topic's sequence identifies each payload independently of the ID order above.
        events.sort_by_key(|event| event.seq);
        for (index, event) in events.iter().enumerate() {
            assert_eq!(event.seq, index as u64 + 1);
            assert_eq!(
                event.data,
                json!({ "n": index }),
                "the row is fetched whole"
            );
        }
    }

    // A second marking changes nothing and so says nothing; the control after it proves the
    // listener was still listening.
    assert_eq!(mark(&pool, &ids).await, 0);
    let control = commit(&pool, 1).await;
    mark(&pool, &control).await;
    assert_eq!(ids_of(&next(&mut feed).await), control);
}

/// A batch larger than one notification can carry is announced in chunks, in id order, none lost.
#[tokio::test]
async fn a_large_marking_is_announced_in_chunks_under_the_payload_limit() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let Some(pool) = pool().await else { return };
    let mut feed = PgAnnouncements::connect(pool.clone(), quiet(&unique("chunks")))
        .await
        .expect("listen");

    let chunk = usize::try_from(ANNOUNCE_CHUNK).expect("small");
    let ids = commit(&pool, 2 * chunk + 50).await;
    assert_eq!(
        mark(&pool, &ids).await,
        u64::try_from(ids.len()).expect("small")
    );

    let mut heard = Vec::new();
    for expected in [chunk, chunk, 50] {
        let part = ids_of(&next(&mut feed).await);
        assert_eq!(part.len(), expected);
        heard.extend(part);
    }
    assert_eq!(heard, ids, "every id once, in order");
}

/// A listener whose connection is killed reports a gap, then hears again without a restart.
#[tokio::test]
async fn a_killed_listener_reports_a_gap_and_then_hears_again() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let Some(pool) = pool().await else { return };
    let name = unique("killed");
    let mut feed = PgAnnouncements::connect(pool.clone(), quiet(&name))
        .await
        .expect("listen");

    let killed: i64 = sqlx::query_scalar(
        "SELECT count(pg_terminate_backend(pid)) FROM pg_stat_activity WHERE application_name = $1",
    )
    .bind(&name)
    .fetch_one(&pool)
    .await
    .expect("terminate");
    assert_eq!(
        killed, 1,
        "the listener's own connection was found by its name"
    );

    assert_eq!(next(&mut feed).await, Announcement::Gap);

    let ids = commit(&pool, 1).await;
    mark(&pool, &ids).await;
    assert_eq!(ids_of(&next(&mut feed).await), ids, "listening resumed");
}

/// A listener that hears nothing at all for its silence limit is treated as deaf: replaced, and a
/// gap reported. Silence is not evidence that nothing happened.
#[tokio::test]
async fn hearing_nothing_for_the_silence_limit_is_a_gap() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let Some(pool) = pool().await else { return };
    let mut settings = quiet(&unique("silent"));
    settings.silence = Duration::from_millis(400);
    let mut feed = PgAnnouncements::connect(pool.clone(), settings)
        .await
        .expect("listen");

    assert_eq!(next(&mut feed).await, Announcement::Gap);

    let ids = commit(&pool, 1).await;
    mark(&pool, &ids).await;
    assert_eq!(ids_of(&next(&mut feed).await), ids, "the replacement hears");
}

/// The time between calls is not silence: what is announced while the caller is busy waits on the
/// socket. A caller slower than the silence limit still gets it — not a replaced listener, a gap,
/// and the announcement lost with the old socket. The sleep is the slowness under test: twice the
/// limit, so a limit that counted the caller's busy time as silence fails here every time, and no
/// extra slowness can fail the right one.
#[tokio::test]
async fn a_caller_slower_than_the_silence_limit_loses_nothing() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let Some(pool) = pool().await else { return };
    let mut settings = quiet(&unique("slow-caller"));
    settings.silence = Duration::from_millis(300);
    let mut feed = PgAnnouncements::connect(pool.clone(), settings)
        .await
        .expect("listen");
    let first = commit(&pool, 1).await;
    mark(&pool, &first).await;
    assert_eq!(ids_of(&next(&mut feed).await), first);

    let second = commit(&pool, 1).await;
    mark(&pool, &second).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(ids_of(&next(&mut feed).await), second);
}

/// The control for the silence test: with a heartbeat faster than the silence limit, a listener on
/// a quiet channel reports nothing at all — so the gap above is the silence limit working, not a
/// listener that reports gaps regardless.
#[tokio::test]
async fn a_heartbeat_keeps_a_quiet_listener_from_reporting_a_gap() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let Some(pool) = pool().await else { return };
    let mut settings = quiet(&unique("beating"));
    settings.silence = Duration::from_millis(400);
    settings.heartbeat = Some(Duration::from_millis(100));
    let mut feed = PgAnnouncements::connect(pool.clone(), settings)
        .await
        .expect("listen");

    // The first heartbeat is news once: the listener can vouch from here. Then nothing.
    assert_eq!(next(&mut feed).await, Announcement::Heard);
    let quiet_spell = tokio::time::timeout(Duration::from_secs(2), feed.next()).await;
    assert!(
        quiet_spell.is_err(),
        "a heartbeating listener reported something on a quiet channel: {quiet_spell:?}"
    );
}

/// A listener vouches for this process only once it has heard something since it opened: open is
/// not enough (a `LISTEN` through a transaction-mode pooler opens and never hears). Lost, it stops
/// vouching; its replacement vouches again at its first heartbeat, reported as `Heard`.
#[tokio::test]
async fn a_listener_vouches_only_from_its_first_heartbeat_until_it_is_lost() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let Some(pool) = pool().await else { return };
    let name = unique("vouching");
    let mut settings = quiet(&name);
    settings.heartbeat = Some(Duration::from_millis(200));
    let mut feed = PgAnnouncements::connect(pool.clone(), settings)
        .await
        .expect("listen");
    assert!(!feed.listening(), "open, but nothing heard yet");

    assert_eq!(next(&mut feed).await, Announcement::Heard);
    assert!(feed.listening());

    let killed: i64 = sqlx::query_scalar(
        "SELECT count(pg_terminate_backend(pid)) FROM pg_stat_activity WHERE application_name = $1",
    )
    .bind(&name)
    .fetch_one(&pool)
    .await
    .expect("terminate");
    assert_eq!(
        killed, 1,
        "the listener's own connection, not its fetch connection"
    );
    assert_eq!(next(&mut feed).await, Announcement::Gap);
    assert!(!feed.listening(), "a new session has heard nothing yet");

    assert_eq!(next(&mut feed).await, Announcement::Heard);
    assert!(feed.listening(), "the replacement vouches again");
}

/// Rows say the same as a heartbeat: a listener whose first news is a marking vouches from then.
#[tokio::test]
async fn a_listener_whose_first_news_is_rows_vouches_from_them() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let Some(pool) = pool().await else { return };
    let mut feed = PgAnnouncements::connect(pool.clone(), quiet(&unique("rows-first")))
        .await
        .expect("listen");
    assert!(!feed.listening());

    let ids = commit(&pool, 1).await;
    mark(&pool, &ids).await;
    assert_eq!(ids_of(&next(&mut feed).await), ids);
    assert!(feed.listening());
}

/// A fetch that cannot run yet — the outbox is locked out from under it — waits, and one whose
/// connection dies while it waits is retried on a new connection: neither is reported. The rows are
/// durable, and a gap would send every stream on the process to "not live". No clock in it: the
/// test acts when Postgres says the fetch is waiting on the lock.
#[tokio::test]
async fn a_fetch_that_cannot_run_yet_is_retried_rather_than_reported() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let Some(pool) = pool().await else { return };
    let name = unique("retried");
    let fetcher = format!("{name}-fetch");
    let mut feed = PgAnnouncements::connect(pool.clone(), quiet(&name))
        .await
        .expect("listen");
    let ids = commit(&pool, 2).await;
    mark(&pool, &ids).await;

    let locked = hold_the_outbox(&pool).await;
    let heard = tokio::spawn(async move {
        let heard = next(&mut feed).await;
        (heard, feed.listening())
    });
    waiting_on_the_lock(&pool, &fetcher).await;
    assert_eq!(terminate(&pool, &fetcher).await, 1, "the fetch connection");
    // The retry, on a new connection, waits on the same lock.
    waiting_on_the_lock(&pool, &fetcher).await;
    locked.rollback().await.expect("let go");

    let (heard, listening) = heard.await.expect("task");
    assert_eq!(ids_of(&heard), ids, "the rows, once they could be read");
    assert!(
        listening,
        "a fetch that succeeded on retry leaves the process vouching"
    );
}

/// The control for the retry: past the deadline it IS a gap — and the deadline bounds the whole
/// fetch, attempts included, so it comes in less than one attempt's `timeout`. A process that hears
/// what was marked and cannot read it does not vouch for its streams.
#[tokio::test]
async fn a_fetch_still_failing_at_its_deadline_is_a_gap() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let Some(pool) = pool().await else { return };
    let mut settings = quiet(&unique("deadline"));
    settings.fetch_deadline = Duration::from_millis(700);
    let attempt = settings.timeout;
    let mut feed = PgAnnouncements::connect(pool.clone(), settings)
        .await
        .expect("listen");
    let ids = commit(&pool, 1).await;
    mark(&pool, &ids).await;

    let locked = hold_the_outbox(&pool).await;
    let started = std::time::Instant::now();
    let heard = next(&mut feed).await;
    let took = started.elapsed();
    locked.rollback().await.expect("let go");
    assert_eq!(heard, Announcement::Gap);
    assert!(took < attempt, "an attempt ran past the deadline: {took:?}");
    assert!(
        !feed.listening(),
        "it hears what was marked and cannot read it"
    );
}

/// A process whose fetch gave up vouches again once the outbox can be read — checked at each
/// heartbeat, so it need not wait for the next sale — and not before.
#[tokio::test]
async fn a_process_whose_fetch_gave_up_vouches_again_once_the_outbox_reads() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let Some(pool) = pool().await else { return };
    let mut settings = quiet(&unique("recovers"));
    settings.fetch_deadline = Duration::from_millis(700);
    settings.heartbeat = Some(Duration::from_millis(100));
    let mut feed = PgAnnouncements::connect(pool.clone(), settings)
        .await
        .expect("listen");
    assert_eq!(next(&mut feed).await, Announcement::Heard);
    let ids = commit(&pool, 1).await;
    mark(&pool, &ids).await;

    let locked = hold_the_outbox(&pool).await;
    assert_eq!(next(&mut feed).await, Announcement::Gap);
    assert!(!feed.listening());
    // Heartbeats keep arriving, and the probe each one triggers cannot read the outbox either.
    let still = tokio::time::timeout(Duration::from_millis(1_500), feed.next()).await;
    assert!(
        still.is_err(),
        "it vouched again while the outbox could not be read: {still:?}"
    );
    assert!(!feed.listening());

    locked.rollback().await.expect("let go");
    assert_eq!(next(&mut feed).await, Announcement::Heard);
    assert!(feed.listening(), "the probe read the outbox");
}

/// A listener that can never hear — on a transaction-mode pooler, say — must not report a gap every
/// silence period for ever: each replacement that hears nothing waits longer before the next. And
/// one that hears again is healthy at once: the next replacement is immediate.
#[tokio::test]
async fn a_listener_that_never_hears_backs_off_until_it_hears() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let Some(pool) = pool().await else { return };
    let mut settings = quiet(&unique("deaf"));
    settings.silence = Duration::from_millis(300);
    settings.retry = Duration::from_millis(300);
    let mut feed = PgAnnouncements::connect(pool.clone(), settings)
        .await
        .expect("listen");

    // Silence, replace, gap — three times, with nothing heard in between.
    let started = std::time::Instant::now();
    let mut gaps = Vec::new();
    for _ in 0..3 {
        assert_eq!(next(&mut feed).await, Announcement::Gap);
        gaps.push(started.elapsed());
    }
    // Without the backoff, each gap is one silence period (300 ms) after the last. With it, the
    // replacements wait 300, 600 and 1,200 ms (plus up to half again) on top of the silences.
    // Lower bounds only — they are the backoff's own minimums, so no slowness can break them.
    assert!(
        gaps[2] >= Duration::from_millis(2_900),
        "the gaps did not slow down: {gaps:?}"
    );
    let third = gaps[2].saturating_sub(gaps[1]);
    assert!(
        third >= Duration::from_millis(1_500),
        "the third replacement waited less than its backoff: {gaps:?}"
    );

    // Heard: the backoff is over, and the next silence is replaced at once.
    let ids = commit(&pool, 1).await;
    mark(&pool, &ids).await;
    assert_eq!(ids_of(&next(&mut feed).await), ids);
    // One silence and one open, like the third replacement — without its backoff of at least
    // 1.2 s, which is what separates the two whatever an open costs on this machine.
    let healthy = std::time::Instant::now();
    assert_eq!(next(&mut feed).await, Announcement::Gap);
    assert!(
        healthy.elapsed() < third,
        "a listener that heard was replaced after a backoff: {:?} vs {third:?}",
        healthy.elapsed()
    );
}

/// Opening a listener is bounded even when the server takes the connection and then never answers
/// the `LISTEN` — what a `PgBouncer` with no free server connection does for up to its
/// `query_wait_timeout`.
#[tokio::test]
async fn opening_a_listener_that_is_never_answered_gives_up_in_time() {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let server = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = server.local_addr().expect("addr").port();
    // Accepts, completes the startup handshake (authentication ok, ready for query), and then
    // reads whatever comes and answers nothing.
    let silent = tokio::spawn(async move {
        let mut held = Vec::new();
        loop {
            let Ok((mut socket, _)) = server.accept().await else {
                return;
            };
            let mut length = [0_u8; 4];
            if socket.read_exact(&mut length).await.is_err() {
                continue;
            }
            let mut startup = vec![
                0_u8;
                usize::try_from(u32::from_be_bytes(length))
                    .unwrap_or(4)
                    .saturating_sub(4)
            ];
            if socket.read_exact(&mut startup).await.is_err() {
                continue;
            }
            let ready = [b'R', 0, 0, 0, 8, 0, 0, 0, 0, b'Z', 0, 0, 0, 5, b'I'];
            if socket.write_all(&ready).await.is_err() {
                continue;
            }
            held.push(socket);
        }
    });

    let options = sqlx::postgres::PgConnectOptions::new()
        .host("127.0.0.1")
        .port(port)
        .username("nobody")
        .database("nothing")
        .ssl_mode(sqlx::postgres::PgSslMode::Disable);
    let pool = sqlx::postgres::PgPoolOptions::new().connect_lazy_with(options);
    let mut settings = quiet(&unique("unanswered"));
    settings.timeout = Duration::from_millis(500);

    let started = std::time::Instant::now();
    let opened = tokio::time::timeout(
        Duration::from_secs(10),
        PgAnnouncements::connect(pool, settings),
    )
    .await
    .expect("connect returned rather than hanging");
    assert!(
        opened.is_err(),
        "a LISTEN nobody answered was taken as listening"
    );
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "it gave up near its timeout: {:?}",
        started.elapsed()
    );
    silent.abort();
}

/// Terminates the sessions named `application_name`; returns how many.
async fn terminate(pool: &PgPool, application_name: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT count(pg_terminate_backend(pid)) FROM pg_stat_activity WHERE application_name = $1",
    )
    .bind(application_name)
    .fetch_one(pool)
    .await
    .expect("terminate")
}

/// Returns once the session named `application_name` is waiting on a lock, as Postgres reports
/// it — the state a test acts on, rather than a sleep that guesses when it is reached.
async fn waiting_on_the_lock(pool: &PgPool, application_name: &str) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity \
             WHERE application_name = $1 AND wait_event_type = 'Lock'",
        )
        .bind(application_name)
        .fetch_one(pool)
        .await
        .expect("pg_stat_activity");
        if waiting > 0 {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{application_name} never waited on the lock"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Holds an ACCESS EXCLUSIVE lock on the outbox until the returned transaction ends: every read of
/// it waits meanwhile, which is a fetch that cannot run without stopping the database.
async fn hold_the_outbox(pool: &PgPool) -> sqlx::Transaction<'static, sqlx::Postgres> {
    let mut tx = pool.begin().await.expect("begin");
    sqlx::query("LOCK TABLE ever_now_outbox IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await
        .expect("lock");
    tx
}
