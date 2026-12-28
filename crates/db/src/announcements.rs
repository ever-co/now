// SPDX-License-Identifier: Apache-2.0
//! The Postgres side of [`Announcements`]: one `LISTEN` per process, and the announced rows fetched
//! back by id.
//!
//! # Why every process listens
//!
//! Every API process runs a dispatcher and owns a hub, and a row is marked by exactly one
//! dispatcher. If only the process that marked a row published it, a visitor whose stream sat on
//! another pod would never see it. So the marking statement announces the ids
//! ([`OutboxWriter::mark_dispatched`]) and every process — the marking one included — hears them
//! here and publishes them into its own hub.
//!
//! # Honest about what it did not hear
//!
//! A notification sent while a listener is disconnected is gone. So whenever this process cannot
//! prove it heard everything — the connection dropped, nothing at all arrived for
//! [`ListenSettings::silence`] (not even a heartbeat), an announcement could not be read, or its
//! rows could not be fetched before [`ListenSettings::fetch_deadline`] — it returns
//! [`Announcement::Gap`], and the relay tells every subscriber on this process to resynchronise.
//! Silence is never taken as "nothing happened".
//!
//! Until a listener has heard something — a heartbeat, or rows — since it opened,
//! [`listening`](Announcements::listening) is false, and a page that opens a stream meanwhile is
//! told it is not live. The first heartbeat a listener hears is returned as [`Announcement::Heard`],
//! so the relay learns the moment it can vouch again even on a site where nothing is being sold.
//! A fetch that gives up makes it false too — the process hears what was marked and cannot read
//! it — until a fetch succeeds, or a heartbeat's probe of the outbox does (`Heard` again).
//!
//! # And careful about saying so
//!
//! A gap makes every stream on the process re-read its page, so it is not said lightly:
//!
//! - **A slow fetch is retried, not reported.** The rows are durable; a fetch that fails or times
//!   out is tried again with backoff until the deadline, and only then is it a gap. Fetches run on
//!   a connection of their own, so they never queue behind the requests the API is serving.
//! - **A deaf listener backs off.** A reopened listener counts as healthy only once it has heard
//!   something — a heartbeat or an announcement. Until then each replacement waits longer (from
//!   [`ListenSettings::retry`], doubling, to a minute), so a listener that can never hear — a
//!   `DATABASE_URL` on a transaction-mode pooler — reports a gap at a slowing rate, not every
//!   silence period for ever.
//! - **Opening is bounded.** A `LISTEN` can queue in `PgBouncer` (up to its `query_wait_timeout`,
//!   120 s on the hosted pooler); opening gives up after [`ListenSettings::timeout`] and says so.
//!
//! # Its own connections, in session mode
//!
//! `LISTEN` belongs to a session, so the listener holds one connection for its lifetime, opened
//! with the pool's own connect options (`application_name` from [`ListenSettings`]). Fetches and
//! heartbeats share one more (`<application_name>-fetch`). On the hosted environments both go
//! through the session-mode `PgBouncer` (`pg-pooler-session`), where a client keeps its server
//! connection for the whole session; through a transaction-mode pooler the `LISTEN` would be
//! dropped after its own statement, which the heartbeat reports as a deaf listener.
//!
//! A replaced listener is dropped, and `sqlx` sends `UNLISTEN *` on its connection from a task of
//! its own. On a half-open socket that write waits for the kernel to give up on retransmitting
//! (about 15 minutes on Linux's default `tcp_retries2`); the task and its socket are released then.
//! The backoff above bounds how many can be waiting at once.

use std::time::{Duration, Instant};

use async_trait::async_trait;
use ever_now_core::{Announcement, Announcements};
use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgListener, PgPoolOptions};
use tracing::{info, warn};
use ulid::Ulid;

use crate::error::{DbError, DbResult};
use crate::outbox::{DISPATCHED_CHANNEL, OutboxWriter};
use crate::outbox_source::to_event;

/// How a process listens.
#[derive(Debug, Clone)]
pub struct ListenSettings {
    /// `application_name` of the listener's connection, so it can be told apart in
    /// `pg_stat_activity`. The fetch connection carries the same name with `-fetch` appended.
    pub application_name: String,
    /// How often this process sends a heartbeat; `None` sends none (tests of the silence path).
    pub heartbeat: Option<Duration>,
    /// How long the listener may hear nothing at all before it is treated as deaf and replaced.
    pub silence: Duration,
    /// The longest one attempt may take: opening the listener, sending a heartbeat, or one fetch
    /// of announced rows (which also never runs past [`fetch_deadline`](Self::fetch_deadline)).
    pub timeout: Duration,
    /// How long an announcement's rows may take to fetch, across retries, before it is a gap.
    pub fetch_deadline: Duration,
    /// The first reconnect delay; doubled per consecutive deaf or failed attempt, capped at a
    /// minute, with up to half again added at random so the pods of one deployment spread out.
    pub retry: Duration,
}

impl Default for ListenSettings {
    /// A heartbeat every 5 s and a 20 s silence limit: three beats may be lost before a listener is
    /// replaced. 30 s to fetch an announcement's rows, ten attempts' worth at the first delays.
    fn default() -> Self {
        Self {
            application_name: "ever-now-relay".to_owned(),
            heartbeat: Some(Duration::from_secs(5)),
            silence: Duration::from_secs(20),
            timeout: Duration::from_secs(10),
            fetch_deadline: Duration::from_secs(30),
            retry: Duration::from_secs(1),
        }
    }
}

/// Hears [`DISPATCHED_CHANNEL`] and turns what it hears into [`Announcement`]s.
pub struct PgAnnouncements {
    /// Fetches and heartbeats: one connection of the relay's own, never the request pool.
    fetch: PgPool,
    options: PgConnectOptions,
    settings: ListenSettings,
    listener: Option<PgListener>,
    /// When the listener last heard something, or last started waiting after a fetch — moved on
    /// by the time spent outside [`Announcements::next`], which is not silence.
    heard: Instant,
    /// When [`Announcements::next`] last returned.
    returned: Option<Instant>,
    /// Whether the current listener has heard anything at all since it was opened.
    proven: bool,
    /// Whether the last fetch gave up (its deadline passed). Until a fetch, or a probe of the
    /// outbox on a heartbeat, succeeds again, this process cannot vouch for its streams: it hears
    /// what was marked and cannot read it.
    fetch_failing: bool,
    /// Consecutive listeners that were dropped without ever hearing, or failed to open.
    failures: u32,
    outage_told: bool,
    heartbeat: Option<tokio::task::JoinHandle<()>>,
}

impl PgAnnouncements {
    /// Listens now, and returns once the `LISTEN` is in place — or [`ListenSettings::timeout`]
    /// has passed.
    ///
    /// # Errors
    /// [`DbError::Sql`] if the listener cannot connect or `LISTEN` in time.
    pub async fn connect(pool: PgPool, settings: ListenSettings) -> DbResult<Self> {
        let mut this = Self::disconnected(&pool, settings);
        this.listener = Some(this.open().await?);
        this.heard = Instant::now();
        // Until the first call, the listener is not being read either: that time is not silence.
        this.returned = Some(this.heard);
        Ok(this)
    }

    /// Starts without a listener; the first [`Announcements::next`] connects and reports a gap
    /// either way, because nothing before it was heard. The connect options are the pool's own.
    #[must_use]
    pub fn disconnected(pool: &PgPool, settings: ListenSettings) -> Self {
        let options = (*pool.connect_options())
            .clone()
            .application_name(&settings.application_name);
        let fetch = PgPoolOptions::new()
            .max_connections(1)
            .acquire_timeout(settings.timeout)
            .connect_lazy_with(
                options
                    .clone()
                    .application_name(&format!("{}-fetch", settings.application_name)),
            );
        let heartbeat = settings
            .heartbeat
            .map(|every| tokio::spawn(beat(fetch.clone(), every, settings.timeout)));
        Self {
            fetch,
            options,
            settings,
            listener: None,
            heard: Instant::now(),
            returned: None,
            proven: false,
            fetch_failing: false,
            failures: 0,
            outage_told: false,
            heartbeat,
        }
    }

    /// Opens a listener, within [`ListenSettings::timeout`].
    async fn open(&self) -> DbResult<PgListener> {
        let opening = async {
            // A pool of one, as `PgListener::connect` builds: it is how the listener reconnects.
            let pool = PgPoolOptions::new()
                .max_connections(1)
                .max_lifetime(None)
                .idle_timeout(None)
                .acquire_timeout(self.settings.timeout)
                .connect_with(self.options.clone())
                .await?;
            let mut listener = PgListener::connect_with(&pool).await?;
            listener.ignore_pool_close_event(true);
            listener.listen(DISPATCHED_CHANNEL).await?;
            Ok::<_, sqlx::Error>(listener)
        };
        match tokio::time::timeout(self.settings.timeout, opening).await {
            Ok(opened) => opened.map_err(DbError::sql),
            Err(_) => Err(DbError::Sql(format!(
                "the listener did not open within {:?}",
                self.settings.timeout
            ))),
        }
    }

    /// The wait before reopening after `failures` consecutive deaf or failed attempts.
    fn backoff(&self, failures: u32) -> Duration {
        let doubled = self
            .settings
            .retry
            .saturating_mul(1_u32 << failures.saturating_sub(1).min(6))
            .min(Duration::from_secs(60));
        // Up to half again at random, so the pods of one deployment do not reconnect in step.
        let spread = u32::try_from(Ulid::new().random() % 500).unwrap_or(0);
        doubled.saturating_add(doubled.saturating_mul(spread) / 1_000)
    }

    /// Drops the listener. One that never heard anything counts towards the backoff; one that did
    /// was healthy, and is replaced at once.
    fn replace(&mut self) {
        if !self.proven {
            self.failures = self.failures.saturating_add(1);
        }
        self.listener = None;
    }

    /// Fetches the rows an announcement names, retrying until [`ListenSettings::fetch_deadline`].
    /// Anything short of all of them by then is a gap, and leaves this process unable to vouch
    /// for its streams until a fetch succeeds again.
    async fn fetch(&mut self, payload: &str) -> Announcement {
        let fetched = self.fetch_rows(payload).await;
        if let Some(gave_up) = fetched.1 {
            self.fetch_failing = gave_up;
        }
        fetched.0
    }

    /// What [`fetch`](Self::fetch) found, and whether a fetch gave up (`Some(true)`), succeeded
    /// (`Some(false)`), or was never attempted (`None`: the payload named no event ids).
    async fn fetch_rows(&self, payload: &str) -> (Announcement, Option<bool>) {
        let Ok(ids) = payload
            .split(',')
            .map(Ulid::from_string)
            .collect::<Result<Vec<_>, _>>()
        else {
            warn!(
                payload,
                "an announcement named something that is not an event id"
            );
            return (Announcement::Gap, None);
        };
        let deadline = Instant::now() + self.settings.fetch_deadline;
        let mut delay = Duration::from_millis(100);
        let mut attempts = 0_u32;
        loop {
            attempts += 1;
            // No attempt outlives the deadline: one begun just before it would otherwise run a
            // whole `timeout` past it.
            let bound = self
                .settings
                .timeout
                .min(deadline.saturating_duration_since(Instant::now()));
            let attempt = tokio::time::timeout(bound, async {
                let mut conn = self.fetch.acquire().await.map_err(DbError::sql)?;
                OutboxWriter::by_ids(&mut conn, &ids).await
            })
            .await;
            let problem = match attempt {
                Ok(Ok(rows)) if rows.len() == ids.len() => {
                    let now = time::OffsetDateTime::now_utc();
                    return (
                        Announcement::Dispatched(
                            rows.into_iter().map(|row| to_event(row, now)).collect(),
                        ),
                        Some(false),
                    );
                }
                Ok(Ok(rows)) => format!("{} of {} announced rows found", rows.len(), ids.len()),
                Ok(Err(error)) => error.to_string(),
                Err(_) => format!("the fetch took longer than {bound:?}"),
            };
            if Instant::now() + delay >= deadline {
                warn!(attempts, %problem, "announced rows could not be fetched; reporting a gap");
                return (Announcement::Gap, Some(true));
            }
            warn!(attempts, %problem, ?delay, "fetching announced rows failed; retrying");
            tokio::time::sleep(delay).await;
            delay = delay.saturating_mul(2).min(Duration::from_secs(5));
        }
    }
}

impl PgAnnouncements {
    /// Whether the outbox can be read on the fetch connection now: the probe a heartbeat triggers
    /// while fetches are failing. It reads the table (no rows), so a lock that holds fetches up
    /// holds it up too, and a broken connection fails it.
    async fn outbox_readable(&self) -> bool {
        let probe = tokio::time::timeout(self.settings.timeout, async {
            let mut conn = self.fetch.acquire().await?;
            sqlx::query("SELECT 1 FROM ever_now_outbox WHERE false")
                .execute(&mut *conn)
                .await
        })
        .await;
        matches!(probe, Ok(Ok(_)))
    }

    /// One announcement, as [`Announcements::next`] returns it.
    async fn hear(&mut self) -> ever_now_core::Result<Announcement> {
        loop {
            let Some(listener) = self.listener.as_mut() else {
                if self.failures > 0 {
                    tokio::time::sleep(self.backoff(self.failures)).await;
                }
                match self.open().await {
                    Ok(listener) => {
                        self.listener = Some(listener);
                        self.heard = Instant::now();
                        self.proven = false;
                        self.outage_told = false;
                        info!(
                            failures = self.failures,
                            "listening for dispatched rows; this process's streams resynchronise"
                        );
                        return Ok(Announcement::Gap);
                    }
                    Err(error) => {
                        self.failures = self.failures.saturating_add(1);
                        warn!(%error, failures = self.failures, "cannot listen for dispatched rows");
                        // Told once, at the start of an outage, rather than on every attempt: the
                        // reconnect reports the gap again when it succeeds.
                        if !self.outage_told {
                            self.outage_told = true;
                            return Ok(Announcement::Gap);
                        }
                        continue;
                    }
                }
            };

            let quiet = self.heard.elapsed();
            if quiet >= self.settings.silence {
                warn!(
                    ?quiet,
                    proven = self.proven,
                    "the listener heard nothing, not even a heartbeat; replacing it"
                );
                self.replace();
                continue;
            }
            let received = tokio::time::timeout(
                self.settings.silence.saturating_sub(quiet),
                listener.try_recv(),
            )
            .await;
            match received {
                // Re-checked at the top: either something arrives in time or the listener goes.
                Err(_) => {}
                Ok(Ok(Some(notification))) => {
                    // Heard: this listener works, and the backoff it inherited is over.
                    let first = !self.proven;
                    self.proven = true;
                    self.failures = 0;
                    self.heard = Instant::now();
                    if notification.payload().is_empty() {
                        // A heartbeat. The first one a listener hears is news: from here this
                        // process can vouch for its streams again (`listening`) — unless its
                        // fetches are failing, which a heartbeat is the moment to re-check. Rows
                        // announced first say the same by arriving.
                        let recovered = self.fetch_failing && self.outbox_readable().await;
                        if recovered {
                            self.fetch_failing = false;
                            self.heard = Instant::now();
                        }
                        if (first || recovered) && !self.fetch_failing {
                            info!("the relay can vouch for this process's streams again");
                            return Ok(Announcement::Heard);
                        }
                        continue;
                    }
                    let fetched = self.fetch(notification.payload()).await;
                    // The listener was not being read while the rows were fetched, so the time
                    // that took is not silence: what arrived meanwhile is waiting on the socket.
                    self.heard = Instant::now();
                    return Ok(fetched);
                }
                // The connection dropped; sqlx has reconnected and re-issued the `LISTEN`. A new
                // session, so it has to prove itself again.
                Ok(Ok(None)) => {
                    self.heard = Instant::now();
                    self.proven = false;
                    warn!("the listener's connection dropped and was re-established");
                    return Ok(Announcement::Gap);
                }
                Ok(Err(error)) => {
                    warn!(%error, "the listener failed; replacing it");
                    self.replace();
                }
            }
        }
    }
}

impl Drop for PgAnnouncements {
    fn drop(&mut self) {
        if let Some(heartbeat) = self.heartbeat.take() {
            heartbeat.abort();
        }
    }
}

/// Sends an empty announcement every `every`. Every listener counts it as proof it can still hear.
async fn beat(pool: PgPool, every: Duration, timeout: Duration) {
    loop {
        tokio::time::sleep(every).await;
        let sent = tokio::time::timeout(
            timeout,
            sqlx::query("SELECT pg_notify($1, '')")
                .bind(DISPATCHED_CHANNEL)
                .execute(&pool),
        )
        .await;
        if let Ok(Err(error)) = sent {
            tracing::debug!(%error, "relay heartbeat not sent");
        }
    }
}

#[async_trait]
impl Announcements for PgAnnouncements {
    /// A listener is open and has heard something since it opened, and the rows it hears of can
    /// be read. Not merely open: a `LISTEN` through a transaction-mode pooler opens and then hears
    /// nothing, ever; and a pod whose fetches give up would otherwise make every page on it
    /// reload at each announcement.
    fn listening(&self) -> bool {
        self.listener.is_some() && self.proven && !self.fetch_failing
    }

    async fn next(&mut self) -> ever_now_core::Result<Announcement> {
        // The time since the last call returned is not silence: the listener was not being read,
        // and anything sent meanwhile is waiting on its socket. Counted, a caller that took longer
        // than the silence limit between calls had its listener replaced without the socket being
        // read at all, and what was waiting on it lost.
        if let Some(returned) = self.returned.take() {
            self.heard += returned.elapsed();
        }
        let heard = self.hear().await;
        self.returned = Some(Instant::now());
        heard
    }
}
