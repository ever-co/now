// SPDX-License-Identifier: Apache-2.0
//! **A process that booted without its database gets it back when the database comes back.**
//!
//! # The failure this file exists for
//!
//! An API replica that boots while cluster DNS is failing must find the database later. Looked
//! for once, at boot, and never again, the replica would answer `503 no database` on every data
//! route — the Stripe webhooks included — for as long as it ran, while `/healthz` (true without a
//! database) kept it in rotation.
//!
//! # What is asserted, and each assertion's control
//!
//! - The watch reports the database once it answers, with a database that REFUSES first and
//!   answers later — the real shape of the outage, not a database that was fine all along. Its
//!   control is the same watch on an address that never answers, which must NOT report it: a
//!   watch that always said "reachable" would pass the first half alone.
//! - The real binary, booted against a database that refuses, serves `503` on a data route (so
//!   there is something to recover from), and once the database answers it exits with
//!   `EXIT_DATABASE_RECOVERED` so its orchestrator boots it again. The control is the same binary
//!   with `EVER_NOW_DATABASE_RECOVERY=off`: same boot, same database coming back, and it must still be
//!   running and still answering `503` well after the watch would have fired — which is what
//!   proves the exit came from the watch and not from anything else the scenario does.
//!
//! The database-backed cases require Postgres and skip without `DATABASE_URL`, like every
//! integration test here.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::io::Read as _;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ever_now_api::db_recovery::{
    Backoff, DatabaseRecovery, EXIT_DATABASE_RECOVERED, RESTART_STAGGER,
    database_recovery_from_config, restart_stagger, wait_until_reachable,
};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

/// Quick enough for a test, and still more than one attempt inside every window below.
const FAST: Backoff = Backoff {
    first: Duration::from_millis(50),
    max: Duration::from_millis(200),
    attempt_timeout: Duration::from_secs(2),
};

fn database_url() -> Option<String> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — a replica that never \
             gets its database back answers 503 to every payment notification, so this must not \
             be skipped silently"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    Some(url)
}

/// Splits `postgres://user:pass@host:port/db?…` into (the database's `host:port`, the same URL
/// with `host:port` pointed at `127.0.0.1:{port}`).
fn redirect(url: &str, port: u16) -> (String, String) {
    let (scheme_and_user, rest) = url.rsplit_once('@').expect("DATABASE_URL names a host");
    let (authority, tail) = rest.split_once('/').unwrap_or((rest, ""));
    let target = if authority.contains(':') {
        authority.to_owned()
    } else {
        format!("{authority}:5432")
    };
    let redirected = format!("{scheme_and_user}@127.0.0.1:{port}/{tail}");
    (target, redirected)
}

/// A stand-in for the network between the process and its database.
///
/// While `open` is false it accepts each connection and drops it at once, so a connect fails
/// immediately with an I/O error — the way a DNS failure did — rather than being retried inside
/// the driver the way a refused connection is. Once `open` is true it forwards to the database.
async fn gate(target: String) -> (u16, Arc<AtomicBool>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let open = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&open);
    tokio::spawn(async move {
        loop {
            let Ok((mut inbound, _)) = listener.accept().await else {
                return;
            };
            if !flag.load(Ordering::SeqCst) {
                drop(inbound);
                continue;
            }
            let target = target.clone();
            tokio::spawn(async move {
                if let Ok(mut outbound) = TcpStream::connect(&target).await {
                    let _ = tokio::io::copy_bidirectional(&mut inbound, &mut outbound).await;
                }
            });
        }
    });
    (port, open)
}

fn free_port() -> u16 {
    let socket = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    socket.local_addr().unwrap().port()
}

/// The status code of `GET {path}`, or `None` while nothing answers.
async fn status(port: u16, path: &str) -> Option<u16> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.ok()?;
    stream
        .write_all(format!("GET {path} HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n").as_bytes())
        .await
        .ok()?;
    let mut head = [0_u8; 12];
    stream.read_exact(&mut head).await.ok()?;
    std::str::from_utf8(&head[9..12]).ok()?.parse().ok()
}

/// A server process that is killed when the test lets go of it, failed assertion included.
///
/// A failing assertion unwinds past any `kill` written after it, and the server it booted would
/// then outlive the test run, still listening and still holding the test's output pipes, so the
/// run that reports the failure never finishes.
struct Server(Child);

impl std::ops::Deref for Server {
    type Target = Child;
    fn deref(&self) -> &Child {
        &self.0
    }
}

impl std::ops::DerefMut for Server {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Boots the real server binary against `database_url`, with its output kept for the failure
/// message.
fn boot(
    database_url: &str,
    port: u16,
    recovery: Option<&str>,
) -> (Server, Arc<std::sync::Mutex<String>>) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ever-now-api"));
    command
        .env("DATABASE_URL", database_url)
        .env("PORT", port.to_string())
        .env("EVER_NOW_BIND", "127.0.0.1")
        .env("EVER_NOW_WEB_URL", "http://127.0.0.1:8991")
        .env("RUST_LOG", "info")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Whatever the operator's shell carries must not decide which boot this is.
    for name in [
        "EVER_NOW_DATABASE_RECOVERY",
        "EVER_NOW_DEV_MAIL",
        "EVER_NOW_MODERATION_ALLOW_ALL",
        "EVER_NOW_RAIL",
        "EVER_NOW_DEMO_MODE",
        "EVER_NOW_STORAGE_S3_BUCKET",
        "EVER_NOW_STORAGE_FS_DIR",
        "EVER_NOW_TOTP_KEY",
        "OPENROUTER_API_KEY",
    ] {
        command.env_remove(name);
    }
    if let Some(value) = recovery {
        command.env("EVER_NOW_DATABASE_RECOVERY", value);
    }
    let mut child = command.spawn().expect("the server binary starts");
    let log = Arc::new(std::sync::Mutex::new(String::new()));
    for mut pipe in [
        Box::new(child.stdout.take().unwrap()) as Box<dyn std::io::Read + Send>,
        Box::new(child.stderr.take().unwrap()),
    ] {
        let log = Arc::clone(&log);
        std::thread::spawn(move || {
            let mut buffer = [0_u8; 4096];
            while let Ok(read) = pipe.read(&mut buffer) {
                if read == 0 {
                    break;
                }
                log.lock()
                    .unwrap()
                    .push_str(&String::from_utf8_lossy(&buffer[..read]));
            }
        });
    }
    (Server(child), log)
}

async fn wait_for_listener(port: u16, child: &mut Child, log: &std::sync::Mutex<String>) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        if let Some(exit) = child.try_wait().unwrap() {
            panic!(
                "the server exited before listening ({exit}):\n{}",
                log.lock().unwrap()
            );
        }
        if status(port, "/healthz").await == Some(200) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the server never listened:\n{}", log.lock().unwrap());
}

#[test]
fn the_setting_reads_restart_off_and_nothing_else() {
    assert_eq!(
        database_recovery_from_config(None),
        Ok(DatabaseRecovery::Restart)
    );
    assert_eq!(
        database_recovery_from_config(Some("restart")),
        Ok(DatabaseRecovery::Restart)
    );
    assert_eq!(
        database_recovery_from_config(Some("off")),
        Ok(DatabaseRecovery::Off)
    );
    // The control: the parser can refuse. A typo must not quietly pick one of the two.
    for typo in ["", "Off", "0", "false", "restart "] {
        assert!(
            database_recovery_from_config(Some(typo)).is_err(),
            "`{typo}` must refuse to boot"
        );
    }
}

#[test]
fn the_restart_stagger_stays_under_its_bound_and_varies() {
    let draws: Vec<Duration> = (0..64).map(|_| restart_stagger(RESTART_STAGGER)).collect();
    assert!(
        draws.iter().all(|draw| *draw < RESTART_STAGGER),
        "{draws:?}"
    );
    // The control: a constant would pass the bound alone and spread nothing. 64 draws over 5000
    // possible milliseconds that all agree are not random.
    assert!(
        draws.iter().any(|draw| *draw != draws[0]),
        "every draw was {:?}",
        draws[0]
    );
    assert_eq!(restart_stagger(Duration::ZERO), Duration::ZERO);
}

#[tokio::test]
async fn an_address_that_never_answers_is_never_reported_reachable() {
    // Nothing is behind the gate, open or not: this is the control for the next test.
    let (port, _open) = gate("127.0.0.1:1".to_owned()).await;
    let url = format!("postgres://ever_now:ever_now@127.0.0.1:{port}/ever_now");
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        stop.cancel();
    });
    let started = Instant::now();
    assert!(!wait_until_reachable(&url, FAST, &cancel).await);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "a cancelled watch must stop promptly, took {:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn a_database_that_comes_back_is_reported_reachable() {
    let Some(url) = database_url() else {
        return;
    };
    let (target, _) = redirect(&url, 0);
    let (port, open) = gate(target).await;
    let (_, gated) = redirect(&url, port);
    // Refusing first is the point: a database that was reachable all along proves nothing.
    assert!(
        ever_now_db::connect(&gated, 1).await.is_err(),
        "the gate must refuse while closed, or this test is not testing a recovery"
    );
    let cancel = CancellationToken::new();
    let watch = tokio::spawn({
        let cancel = cancel.clone();
        async move { wait_until_reachable(&gated, FAST, &cancel).await }
    });
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(
        !watch.is_finished(),
        "the watch reported a database that was not there"
    );
    open.store(true, Ordering::SeqCst);
    let reachable = tokio::time::timeout(Duration::from_secs(20), watch)
        .await
        .expect("the watch noticed the database within 20 s")
        .unwrap();
    assert!(reachable);
}

#[tokio::test]
async fn the_server_restarts_itself_once_its_database_answers() {
    let Some(url) = database_url() else {
        return;
    };
    let (target, _) = redirect(&url, 0);
    let (gate_port, open) = gate(target).await;
    let (_, gated) = redirect(&url, gate_port);
    let port = free_port();
    let (mut child, log) = boot(&gated, port, None);
    wait_for_listener(port, &mut child, &log).await;
    // There is something to recover from: the data routes are down.
    assert_eq!(
        status(port, "/v1/stats").await,
        Some(503),
        "{}",
        log.lock().unwrap()
    );

    open.store(true, Ordering::SeqCst);
    let deadline = Instant::now() + Duration::from_secs(60);
    let exit = loop {
        if let Some(exit) = child.try_wait().unwrap() {
            break exit;
        }
        assert!(
            Instant::now() < deadline,
            "the server was still running 60 s after its database answered:\n{}",
            log.lock().unwrap()
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert_eq!(
        exit.code(),
        Some(EXIT_DATABASE_RECOVERED),
        "{}",
        log.lock().unwrap()
    );
}

#[tokio::test]
async fn with_recovery_off_the_server_stays_degraded() {
    let Some(url) = database_url() else {
        return;
    };
    let (target, _) = redirect(&url, 0);
    let (gate_port, open) = gate(target).await;
    let (_, gated) = redirect(&url, gate_port);
    let port = free_port();
    let (mut child, log) = boot(&gated, port, Some("off"));
    wait_for_listener(port, &mut child, &log).await;
    assert_eq!(
        status(port, "/v1/stats").await,
        Some(503),
        "{}",
        log.lock().unwrap()
    );

    open.store(true, Ordering::SeqCst);
    // The knocks are timed from the process's boot, not from this line, so a fixed short wait
    // could fall between two knocks on a slow runner and pass for a build that ignores `off`.
    // An attempt in flight when the gate opens ends within `attempt_timeout`, the next knock comes
    // at most `max` later, then the random stagger, then a margin for the drain. A build that
    // watched anyway has exited by now.
    let window = Backoff::SERVER.attempt_timeout
        + Backoff::SERVER.max
        + RESTART_STAGGER
        + Duration::from_secs(3);
    tokio::time::sleep(window).await;
    let still_running = child.try_wait().unwrap().is_none();
    let answer = status(port, "/v1/stats").await;
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        still_running,
        "recovery was off, yet the server exited:\n{}",
        log.lock().unwrap()
    );
    assert_eq!(answer, Some(503), "{}", log.lock().unwrap());
}
