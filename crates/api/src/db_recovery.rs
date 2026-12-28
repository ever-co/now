// SPDX-License-Identifier: Apache-2.0
//! What an API process that booted without its database does when the database comes back.
//!
//! # The failure this exists for
//!
//! The server boots without a database on purpose: health, version and the live stream keep
//! answering, and every data route answers `503 no database`, so a database blip is not an outage
//! of everything. But if the database were looked for exactly ONCE, at boot, a replica that
//! booted while cluster DNS was failing (`failed to lookup address information:
//! Temporary failure in name resolution`), would stay in the degraded mode long after
//! the database was reachable again. Their probes read `/healthz`, which is true without a
//! database, so both stayed `Ready` and kept taking a third of prod's and half of stage's traffic —
//! including the Stripe webhooks, which answered `503` until the rail stopped retrying.
//!
//! # Why a restart, and not a pool attached later
//!
//! A database is not one field. At boot it brings the migrations (applied before any route
//! serves, so no request ever meets a schema that lacks a table), the outbox dispatcher that feeds
//! the live stream, and the checkout rail — and with the rail, whether the direct money lanes shut.
//! Attaching a pool to a running process would open a window in which a data route serves with no
//! checkout rail composed, where a Stripe deployment's direct bid lane is still open. Boot already
//! composes all of it in the right order, so the safe way to "reconnect" is to boot again.
//!
//! So a degraded process watches for the database, and once it answers, it drains and exits with
//! [`EXIT_DATABASE_RECOVERED`]. The orchestrator restarts it (Kubernetes always does; a compose
//! service needs a restart policy), and the new process composes the database in exactly as a
//! healthy first boot does. `EVER_NOW_DATABASE_RECOVERY=off` turns this off: the process stays
//! degraded until somebody restarts it by hand.

use std::time::Duration;

use tokio_util::sync::CancellationToken;

/// The exit status of a process that stops because its database came back.
///
/// `75` is `EX_TEMPFAIL` from `sysexits.h` — "try again later" — and it is distinct from the `1` a
/// boot failure exits with, so a restart count on a pod reads as recovery rather than as a crash.
pub const EXIT_DATABASE_RECOVERED: i32 = 75;

/// How long a recovering process waits for in-flight requests before it exits anyway.
///
/// A graceful drain waits for every open connection, and a live-stream subscriber never closes
/// its own, so without a deadline the drain would wait for the last browser tab to go away.
pub const RECOVERY_DRAIN: Duration = Duration::from_secs(10);

/// The longest a recovering process waits, at random, between "the database answers" and its exit.
///
/// The watch's knocks are timed from each process's own boot, so replicas that booted together
/// during one outage (a node or cluster restart) knock together, find the database together, and
/// without this would all exit within the same second: no endpoint of the Deployment ready at
/// once, `/healthz`, `/version` and the live stream included. A random wait spreads the exits.
pub const RESTART_STAGGER: Duration = Duration::from_secs(5);

/// A random wait in `[0, max)`, different in every process and on every call.
///
/// `RandomState` is seeded from the operating system's randomness once per process, which is all a
/// stagger needs — no generator crate for one number.
#[must_use]
pub fn restart_stagger(max: Duration) -> Duration {
    use std::hash::BuildHasher as _;
    let Ok(max_ms) = u64::try_from(max.as_millis()) else {
        return max;
    };
    if max_ms == 0 {
        return Duration::ZERO;
    }
    let random = std::collections::hash_map::RandomState::new().hash_one(0_u8);
    Duration::from_millis(random % max_ms)
}

/// What a process that booted without its database does about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatabaseRecovery {
    /// Watch for the database; once it answers, drain and exit so the process boots again with it.
    Restart,
    /// Stay without a database until an operator restarts the process.
    Off,
}

/// Reads `EVER_NOW_DATABASE_RECOVERY`: unset or `restart` watches, `off` does not.
///
/// # Errors
/// Any other value — a typo here would otherwise silently choose one of the two.
pub fn database_recovery_from_config(value: Option<&str>) -> Result<DatabaseRecovery, String> {
    match value {
        None | Some("restart") => Ok(DatabaseRecovery::Restart),
        Some("off") => Ok(DatabaseRecovery::Off),
        Some(other) => Err(format!(
            "EVER_NOW_DATABASE_RECOVERY is `{other}`; the values are `restart` (the default: a process \
             that booted without its database restarts once the database answers) and `off` \
             (it stays without one until restarted by hand)."
        )),
    }
}

/// How often the watch knocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Backoff {
    /// The wait before the first attempt, doubled after each failed one.
    pub first: Duration,
    /// The longest wait between two attempts.
    pub max: Duration,
    /// How long one attempt may take before it counts as a failure.
    pub attempt_timeout: Duration,
}

impl Backoff {
    /// What a server uses: quick enough that a DNS blip costs seconds, slow enough that a long
    /// outage costs one connection attempt per replica every half minute.
    pub const SERVER: Self = Self {
        first: Duration::from_secs(2),
        max: Duration::from_secs(30),
        attempt_timeout: Duration::from_secs(10),
    };
}

/// Waits until `url` accepts a connection.
///
/// Returns `true` once it does, and `false` when `cancel` fires first. The connection it opens is
/// closed again before it returns: this answers "is the database back?", and the process that
/// uses the database is the next one.
pub async fn wait_until_reachable(url: &str, backoff: Backoff, cancel: &CancellationToken) -> bool {
    let mut delay = backoff.first;
    loop {
        tokio::select! {
            () = cancel.cancelled() => return false,
            () = tokio::time::sleep(delay) => {}
        }
        let attempt = tokio::time::timeout(backoff.attempt_timeout, ever_now_db::connect(url, 1));
        let outcome = tokio::select! {
            () = cancel.cancelled() => return false,
            outcome = attempt => outcome,
        };
        delay = delay.saturating_mul(2).min(backoff.max);
        match outcome {
            Ok(Ok(pool)) => {
                pool.close().await;
                return true;
            }
            Ok(Err(error)) => {
                tracing::debug!(%error, next_in = ?delay, "database still unreachable");
            }
            Err(_elapsed) => {
                tracing::debug!(next_in = ?delay, "database attempt timed out");
            }
        }
    }
}
