// SPDX-License-Identifier: Apache-2.0
//! The worker's two loops are independent: a mail provider that never answers cannot hold the
//! money loop, and cannot hold shutdown.
//!
//! # Why this file exists
//!
//! Run inline in the worker's one loop, after jobs, rail outcomes and notification fan-out, the
//! mail drain would hold the money path: a send may take the provider's full fifteen-second
//! timeout and a pass may hold fifty of them, so a dead provider would stall settlements and
//! refunds for up to thirteen minutes per tick — the money path (constitution III) waiting on the
//! mail queue. The drain runs on its own task, and this file is the proof: with a provider
//! parked inside `send`, the money loop keeps ticking, and cancellation returns without waiting
//! for the provider.
//!
//! # How the money loop is observed
//!
//! `run` asks the rail for pending outcomes on every pass. The rail context here carries a
//! counting `RailOutcomes` — a heartbeat — so "the money loop is turning" is a number that goes
//! up, with no job to enqueue and no ledger to read.
//!
//! # Isolation on a shared database
//!
//! Both tests start a full `run`, which drains EVERY unsent `mail_outbox` row it finds — other
//! suites leave some behind — so they serialise on `DB_LOCK`, the stuck provider blocks on every
//! send and not only this file's rows, and each assertion is scoped to the recipient it queued.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_notifier_api::{DeliveryError, DeliveryReceipt, MailDelivery, OutboundMail};
use ever_now_payments_api::{PaymentRail, RailEvent, RailOutcomes};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_host::MoneyScope;
use ever_now_plugin_payments_fake::FakeRail;
use ever_now_worker::RailContext;
use sqlx::{PgPool, Row};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

/// See the module doc: two `run`s at once would drain each other's rows into each other's
/// stuck provider.
static DB_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — this file is the only \
             proof that a dead mail provider cannot stall the money loop"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 8).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    for (schema, migrations) in [
        ("p_auction", ever_now_plugin_auction::MIGRATIONS),
        ("p_notify", ever_now_plugin_notify::MIGRATIONS),
        ("p_mail_resend", ever_now_plugin_mail_resend::MIGRATIONS),
    ] {
        apply_migrations(&pool, &MigrationSet { schema, migrations })
            .await
            .expect("plugin migrations");
    }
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

/// Counts the money loop's ticks: `run` asks the rail for pending facts on every pass.
#[derive(Debug, Default)]
struct Heartbeat(AtomicUsize);

#[async_trait]
impl RailOutcomes for Heartbeat {
    async fn pending(&self) -> Vec<RailEvent> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Vec::new()
    }

    async fn acknowledge(&self, _events: &[RailEvent]) {}
}

/// A provider that is asked and never answers until the test opens the gate — a dead Resend,
/// with the row lock held and the request outstanding for as long as the test likes.
#[derive(Debug, Default)]
struct StuckMail {
    asked: AtomicUsize,
    open: AtomicBool,
    gate: Notify,
}

impl StuckMail {
    /// Lets every outstanding and future send through.
    fn release(&self) {
        self.open.store(true, Ordering::SeqCst);
        self.gate.notify_waiters();
    }
}

#[async_trait]
impl MailDelivery for StuckMail {
    fn provider(&self) -> &'static str {
        "stuck"
    }

    async fn send(&self, mail: &OutboundMail) -> Result<DeliveryReceipt, DeliveryError> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        loop {
            // The future is created BEFORE the flag is read: `notify_waiters` wakes every
            // `Notified` that exists at the time of the call, so a release that lands between
            // the read and the await is not lost.
            let notified = self.gate.notified();
            if self.open.load(Ordering::SeqCst) {
                break;
            }
            notified.await;
        }
        Ok(DeliveryReceipt {
            provider_id: Some(format!("stuck-{}", mail.id)),
        })
    }
}

struct Running {
    handle: tokio::task::JoinHandle<()>,
    cancel: CancellationToken,
    heartbeat: Arc<Heartbeat>,
}

/// Starts a full worker `run` on this test's own rail, with the given provider.
fn start(pool: &PgPool, mail: Arc<StuckMail>) -> Running {
    let name =
        ever_now_core::Rail::new(format!("fake-{}", unique("mailloop"))).expect("a valid rail key");
    let rail = Arc::new(FakeRail::named(name));
    let scope = MoneyScope::from_parts(None, Some(rail.rail().as_str())).expect("scope");
    let heartbeat = Arc::new(Heartbeat::default());
    let context = RailContext {
        rail: Arc::clone(&rail) as Arc<dyn PaymentRail>,
        outcomes: vec![Arc::clone(&heartbeat) as Arc<dyn RailOutcomes>],
        // This test is about the MAIL loop; it books no checkout.
        checkout: None,
    };
    let cancel = CancellationToken::new();
    let handle = tokio::spawn(ever_now_worker::run(
        pool.clone(),
        scope,
        context,
        Some(mail as Arc<dyn MailDelivery>),
        "http://127.0.0.1:0".to_owned(),
        Duration::from_millis(20),
        cancel.clone(),
    ));
    Running {
        handle,
        cancel,
        heartbeat,
    }
}

async fn queue(pool: &PgPool, to: &str) -> i64 {
    sqlx::query(
        "INSERT INTO mail_outbox (to_email, subject, body) VALUES ($1, $2, $3) RETURNING id",
    )
    .bind(to)
    .bind(format!("Subject for {to}"))
    .bind(format!("Body for {to}\n"))
    .fetch_one(pool)
    .await
    .expect("queue mail")
    .try_get("id")
    .expect("id")
}

async fn is_sent(pool: &PgPool, id: i64) -> bool {
    sqlx::query_scalar::<_, bool>("SELECT sent_at IS NOT NULL FROM mail_outbox WHERE id = $1")
        .bind(id)
        .fetch_one(pool)
        .await
        .expect("outbox row")
}

/// How many unsent rows the drain will reach before `id`: it sends oldest first.
async fn rows_ahead(pool: &PgPool, id: i64) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM mail_outbox WHERE sent_at IS NULL AND id < $1")
        .bind(id)
        .fetch_one(pool)
        .await
        .expect("the backlog ahead of this row")
}

/// Polls `check` until it holds, failing loudly past `budget`.
async fn wait_until(what: &str, budget: Duration, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + budget;
    while !check() {
        assert!(
            Instant::now() < deadline,
            "{what} did not happen within {budget:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// (Control: with the drain inlined back into the money loop, as it was, the
/// heartbeat stops the moment the provider is asked and the five-tick wait below times out.)
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_provider_that_never_answers_does_not_hold_the_money_loop() {
    let Some(pool) = pool().await else { return };
    let _serial = DB_LOCK.lock().await;
    let mail = Arc::new(StuckMail::default());
    let to = format!("{}@example.test", unique("stuck"));
    let id = queue(&pool, &to).await;

    let running = start(&pool, Arc::clone(&mail));
    // The mail loop reaches the provider and stays there: a row lock held, a request
    // outstanding, and nothing will answer until this test says so.
    wait_until("the provider was asked", Duration::from_secs(10), || {
        mail.asked.load(Ordering::SeqCst) >= 1
    })
    .await;
    assert!(!is_sent(&pool, id).await, "nothing has been answered yet");

    // Meanwhile the money loop keeps turning — counted from the end of its FIRST pass. Each pass
    // drains every due job in the database before it ticks, and on a shared database the first one
    // inherits whatever other suites left due: since spec 033 that includes a `slot.started` job
    // for every sale they made, due at the sale, which a worker takes once and puts back to its
    // capture's next check. That backlog is the queue's business, not the mail's; what this test
    // measures is that a hung provider stops no pass after it.
    wait_until(
        "the money loop finished its first pass",
        Duration::from_secs(60),
        || running.heartbeat.0.load(Ordering::SeqCst) >= 1,
    )
    .await;
    let before = running.heartbeat.0.load(Ordering::SeqCst);
    // A budget for each tick, not for the five together (spec 033): the passes after the first still
    // carry what other suites left behind (rechecks coming due, chains the first pass set off), and
    // on a shared database and a crowded runner thirty seconds for all five measured that backlog
    // rather than the mail. The regression this guards does not tick at all while the provider
    // hangs, which no budget hides.
    for tick in 1..=5 {
        wait_until(
            &format!("the money loop's tick {tick} of 5 while the provider hung"),
            Duration::from_secs(60),
            || running.heartbeat.0.load(Ordering::SeqCst) >= before + tick,
        )
        .await;
    }
    assert!(
        !is_sent(&pool, id).await,
        "the send is still outstanding while the money loop turns — the ticks were not \
         because the provider answered"
    );

    // Open the gate: the mail loop delivers and commits on its own.
    //
    // The drain sends oldest first, so on a shared database every unsent row other suites left
    // behind (login mails, notifications nobody drained) goes out BEFORE this one, at whatever
    // rate the machine allows. A flat ten seconds therefore measured that backlog, not the mail:
    // 600 older rows reproduced CI's "not delivered once the provider answered" exactly. So the
    // ten seconds are a STALL budget: the row must be sent, and until it is, the backlog ahead of
    // it must keep shrinking, never sitting still for ten seconds. A loop that stopped delivering
    // still fails here, after ten seconds, as before.
    mail.release();
    let stall = Duration::from_secs(10);
    let mut ahead = rows_ahead(&pool, id).await;
    let mut progressed = Instant::now();
    while !is_sent(&pool, id).await {
        let now_ahead = rows_ahead(&pool, id).await;
        if now_ahead < ahead {
            ahead = now_ahead;
            progressed = Instant::now();
        }
        assert!(
            progressed.elapsed() < stall,
            "the row was not delivered once the provider answered: nothing ahead of it was sent \
             for {stall:?} ({ahead} older rows still unsent)"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    running.cancel.cancel();
    tokio::time::timeout(Duration::from_secs(5), running.handle)
        .await
        .expect("run returns after cancel")
        .expect("run task");
}

/// A cancelled worker does not wait for the outstanding send — that could take up to the
/// provider's timeout per row, past any orchestrator's grace period. Cancellation drops the pass: its transaction
/// rolls back and the row is unsent for the next worker.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancellation_returns_promptly_while_a_send_is_outstanding() {
    let Some(pool) = pool().await else { return };
    let _serial = DB_LOCK.lock().await;
    let mail = Arc::new(StuckMail::default());
    let to = format!("{}@example.test", unique("abandoned"));
    let id = queue(&pool, &to).await;

    let running = start(&pool, Arc::clone(&mail));
    wait_until("the provider was asked", Duration::from_secs(10), || {
        mail.asked.load(Ordering::SeqCst) >= 1
    })
    .await;

    running.cancel.cancel();
    let returned = tokio::time::timeout(Duration::from_secs(3), running.handle).await;
    assert!(
        returned.is_ok(),
        "run must return within 3 s of cancel while the provider is still not answering"
    );
    returned.expect("timed").expect("run task");
    // The abandoned send's transaction rolled back: the row is unsent, for the next worker.
    assert!(!is_sent(&pool, id).await);
    // Control: the provider really was hung on a send when the worker left.
    assert!(mail.asked.load(Ordering::SeqCst) >= 1);
    mail.release();
}
