// SPDX-License-Identifier: Apache-2.0
//! Endpoints, and the fan-out that turns committed events into addressed deliveries.

use ever_now_core::{EverNowError, Result};
use serde::Serialize;
use sqlx::{PgConnection, Row as _};
use time::{Duration, OffsetDateTime};
use ulid::Ulid;

use crate::catalogue::CATALOGUE;
use crate::pins::{self, Pins};
use crate::sign::mint_secret;
use crate::upstream;

/// A registered endpoint, as a caller may see it — **without the secret**.
///
/// The secret is on this struct's absence rather than behind a filter: it is returned exactly once,
/// by [`register`], and nothing reads it back afterwards except the signer. A field here would be a
/// field somebody serialises into a list route, and a signing key in a list route is a signing key
/// in a log.
#[derive(Debug, Clone, Serialize)]
pub struct Endpoint {
    /// ULID.
    pub id: String,
    /// Where deliveries go.
    pub url: String,
    /// The types this endpoint wants. **Empty means all.**
    pub event_types: Vec<String>,
    /// The version each pinned type is posted at (spec 033 FR-002); a type absent here is posted
    /// at its current version. See [`crate::pins`].
    pub event_versions: Pins,
    /// When the ladder gave up on it repeatedly, or `None` while it is live.
    pub disabled_at: Option<OffsetDateTime>,
}

/// What [`register`] hands back: the endpoint, and the one and only sight of its secret.
#[derive(Debug, Clone)]
pub struct Registered {
    /// The endpoint.
    pub endpoint: Endpoint,
    /// `whsec_…`. Shown to the operator now or never — no route reads it back.
    pub secret: String,
}

/// Whether this is somewhere a signed payload may be posted.
///
/// `https` everywhere, with one exception: **loopback over `http`**. A payload that never leaves
/// the machine is not "in the clear" in any sense the rule is about, and the exception is what lets
/// an integrator — and `webhooks.spec.ts` — run a receiver locally and see a real signed delivery
/// before pointing this at production. Every other `http` URL is refused, because the rule exists
/// for the hop across somebody else's network.
///
/// Loopback is matched by HOST rather than by prefix: `http://127.0.0.1.evil.test/` starts with the
/// same eleven characters and is somebody else's machine.
fn is_deliverable_url(url: &str) -> bool {
    if url.starts_with("https://") {
        return true;
    }
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    let authority = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .rsplit('@')
        .next()
        .unwrap_or_default();
    let host = authority
        .rsplit_once(':')
        .map_or(authority, |(host, _)| host);
    matches!(host, "127.0.0.1" | "localhost" | "[::1]" | "::1")
}

/// The topics an account owns — the only events an endpoint of theirs may be sent, and the only
/// ones `GET /v1/events` will replay to them.
///
/// # This is the tenancy boundary, and it is fail-closed
///
/// Without it, every live endpoint would be addressed every committed event: one operator
/// registering one webhook would receive every OTHER seller's bids, sales, refunds and contact
/// exchanges — a cross-tenant leak with a delivery receipt, sent to an address its recipient
/// chose. The schema states the rule (`endpoint.account_id` is commented "Deliveries are the
/// operator's own events; there is no cross-account fan-out"), and the pass reads the column.
///
/// So ownership is decided HERE, by construction, from topics whose NAME contains the owner:
///
/// * `account/{id}` — the account's own lifecycle. Theirs by definition.
/// * `money/{id}` — refunds where they are the payer. Same.
/// * `seller/{handle}` — their market, when they hold a root handle. A handle is unique to an
///   account (`account.handle` is `UNIQUE`), so the name IS the ownership proof.
///
/// **Everything else is refused, including topics that do not exist yet.** `tag:…` and `boards/…`
/// are public aggregates belonging to nobody; `slot/…` is a conversation between two parties, and
/// resolving its sides means reading `p_auction`'s tables from this plugin — a dependency this
/// architecture does not permit and a deployment without that plugin could not satisfy. An operator
/// will ask for slot events, and the answer is a seam the auction plugin publishes through, not a
/// join across schemas here. Until then the omission costs a feature; the other default — "deliver
/// anything unclassified" — costs somebody else's data, and would ship that leak silently the day a
/// new topic was added.
#[must_use]
pub fn owned_topics(account_id: &str, handle: Option<&str>) -> Vec<String> {
    let mut topics = vec![
        format!("account/{account_id}"),
        format!("money/{account_id}"),
    ];
    if let Some(handle) = handle.filter(|handle| !handle.is_empty()) {
        topics.push(format!("seller/{handle}"));
    }
    topics
}

/// Registers an endpoint for `account_id` and mints its signing secret.
///
/// `event_types` empty means every type. That default is deliberate and is the opposite of the
/// cautious-looking one: an endpoint registered without a filter that received NOTHING would be
/// indistinguishable from a broken integration, and is the first thing an operator opens a ticket
/// about.
///
/// # Errors
/// [`EverNowError::Invalid`] for a URL that is not absolute `https` — a webhook to `http` is a signed
/// payload sent in the clear, and to a relative path is a configuration error that would otherwise
/// fail eight times over twenty-four hours before anyone noticed. **Loopback `http` is the one
/// exception**; see [`is_deliverable_url`].
/// [`EverNowError::Upstream`] on storage failure.
pub async fn register(
    conn: &mut PgConnection,
    account_id: &str,
    url: &str,
    event_types: &[String],
) -> Result<Registered> {
    register_for(conn, Owner::Account(account_id), url, event_types).await
}

/// Who owns an endpoint: one account, or one seller workspace (spec 034 FR-034) — never both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner<'a> {
    /// A person's or a seller's own account.
    Account(&'a str),
    /// A seller workspace: the endpoint hears every account the workspace owns.
    Workspace(&'a str),
}

/// [`register`] for either owner. The account half is [`register`]'s behaviour, byte for byte.
///
/// # Errors
/// As [`register`].
pub async fn register_for(
    conn: &mut PgConnection,
    owner: Owner<'_>,
    url: &str,
    event_types: &[String],
) -> Result<Registered> {
    register_pinned(conn, owner, url, event_types, &Pins::new()).await
}

/// [`register_for`] with version pins (spec 033 FR-002), each validated against the catalogue
/// before anything is written.
///
/// # Errors
/// As [`register`]; [`EverNowError::Invalid`] for a pin the catalogue cannot honour.
pub async fn register_pinned(
    conn: &mut PgConnection,
    owner: Owner<'_>,
    url: &str,
    event_types: &[String],
    event_versions: &Pins,
) -> Result<Registered> {
    pins::validate(CATALOGUE, event_versions).map_err(EverNowError::invalid)?;
    let (account_id, workspace_id) = match owner {
        Owner::Account(id) => (Some(id), None),
        Owner::Workspace(id) => (None, Some(id)),
    };
    let url = url.trim();
    if !is_deliverable_url(url) {
        return Err(EverNowError::invalid(
            "a webhook endpoint is an absolute https URL, because http would send a signed payload in the clear",
        ));
    }
    let secret = mint_secret()?;
    let id = Ulid::new().to_string();
    // `since_outbox_id` is the newest event that exists RIGHT NOW, so this endpoint hears what
    // happens next and not the whole history of the product. A subscription that opened with a
    // year of backlog would be a surprise bill for the receiver and a queue that never drains for
    // us, and neither is what anybody means by "send me your events".
    sqlx::query(
        "INSERT INTO p_webhooks.endpoint
             (id, account_id, url, secret, event_types, since_outbox_id, workspace_id,
              event_versions, seen)
         VALUES ($1, $2, $3, $4, $5, COALESCE((SELECT MAX(id) FROM ever_now_outbox), ''), $6, $7,
                 pg_current_snapshot())",
    )
    .bind(&id)
    .bind(account_id)
    .bind(url)
    .bind(&secret)
    .bind(event_types)
    .bind(workspace_id)
    .bind(pins_json(event_versions))
    .execute(&mut *conn)
    .await
    .map_err(|error| {
        // The unique live URL per workspace is the idempotency guard (spec 034 FR-017).
        if error.to_string().contains("webhook_endpoint_workspace_url") {
            EverNowError::Conflict(format!(
                "endpoint_exists: {url} is already a live endpoint of this workspace; disable it \
                 first to register it again with a new secret"
            ))
        } else {
            upstream(error)
        }
    })?;

    Ok(Registered {
        endpoint: Endpoint {
            id,
            url: url.to_owned(),
            event_types: event_types.to_vec(),
            event_versions: event_versions.clone(),
            disabled_at: None,
        },
        secret,
    })
}

/// Every endpoint an account has registered, newest first. Never the secrets.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn list(conn: &mut PgConnection, account_id: &str) -> Result<Vec<Endpoint>> {
    let rows = sqlx::query(
        "SELECT id, url, event_types, event_versions, disabled_at FROM p_webhooks.endpoint
          WHERE account_id = $1 ORDER BY created_at DESC",
    )
    .bind(account_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter().map(endpoint_row).collect()
}

fn endpoint_row(row: &sqlx::postgres::PgRow) -> Result<Endpoint> {
    Ok(Endpoint {
        id: row.try_get("id").map_err(upstream)?,
        url: row.try_get("url").map_err(upstream)?,
        event_types: row.try_get("event_types").map_err(upstream)?,
        event_versions: pins::from_json(
            &row.try_get::<serde_json::Value, _>("event_versions")
                .map_err(upstream)?,
        ),
        disabled_at: row.try_get("disabled_at").map_err(upstream)?,
    })
}

fn pins_json(pins: &Pins) -> serde_json::Value {
    serde_json::Value::Object(
        pins.iter()
            .map(|(event_type, version)| (event_type.clone(), serde_json::Value::from(*version)))
            .collect(),
    )
}

/// Replaces one live endpoint's pins (spec 033 FR-002), scoped to its owner in the statement.
/// `None` for "not this owner's", "not there" and "disabled" alike, so an id cannot be probed;
/// otherwise the endpoint as it now stands.
///
/// # Errors
/// [`EverNowError::Invalid`] for a pin the catalogue cannot honour — nothing is written;
/// [`EverNowError::Upstream`] on storage failure.
pub async fn set_pins(
    conn: &mut PgConnection,
    owner: Owner<'_>,
    endpoint_id: &str,
    event_versions: &Pins,
) -> Result<Option<Endpoint>> {
    pins::validate(CATALOGUE, event_versions).map_err(EverNowError::invalid)?;
    let (account_id, workspace_id) = match owner {
        Owner::Account(id) => (Some(id), None),
        Owner::Workspace(id) => (None, Some(id)),
    };
    let row = sqlx::query(
        "UPDATE p_webhooks.endpoint SET event_versions = $4
          WHERE id = $1 AND disabled_at IS NULL
            AND account_id IS NOT DISTINCT FROM $2 AND workspace_id IS NOT DISTINCT FROM $3
          RETURNING id, url, event_types, event_versions, disabled_at",
    )
    .bind(endpoint_id)
    .bind(account_id)
    .bind(workspace_id)
    .bind(pins_json(event_versions))
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.as_ref().map(endpoint_row).transpose()
}

/// Every endpoint a seller workspace has registered, newest first. Never the secrets.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn list_for_workspace(
    conn: &mut PgConnection,
    workspace_id: &str,
) -> Result<Vec<Endpoint>> {
    let rows = sqlx::query(
        "SELECT id, url, event_types, event_versions, disabled_at FROM p_webhooks.endpoint
          WHERE workspace_id = $1 ORDER BY created_at DESC, id DESC",
    )
    .bind(workspace_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter().map(endpoint_row).collect()
}

/// Disables one live endpoint of a workspace, scoped in the statement. `false` for "not this
/// workspace's", "not there" and "already off" alike, so an id cannot be probed across workspaces.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn disable_for_workspace(
    conn: &mut PgConnection,
    workspace_id: &str,
    endpoint_id: &str,
) -> Result<bool> {
    let updated = sqlx::query(
        "UPDATE p_webhooks.endpoint SET disabled_at = now()
          WHERE id = $1 AND workspace_id = $2 AND disabled_at IS NULL",
    )
    .bind(endpoint_id)
    .bind(workspace_id)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(updated.rows_affected() > 0)
}

/// The topics a seller workspace owns: every topic each of its accounts owns ([`owned_topics`]),
/// plus `workspace/{id}` for events about the workspace itself.
///
/// Read from the core `account` table — the one place a workspace's accounts are recorded — on every
/// fan-out pass and every replay, so an account created a second ago is heard and an account of
/// another workspace never is.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn workspace_topics(conn: &mut PgConnection, workspace_id: &str) -> Result<Vec<String>> {
    let rows = sqlx::query("SELECT id, handle FROM account WHERE workspace_id = $1 ORDER BY id")
        .bind(workspace_id)
        .fetch_all(&mut *conn)
        .await
        .map_err(upstream)?;
    let mut topics = vec![format!("workspace/{workspace_id}")];
    for row in &rows {
        let id: String = row.try_get("id").map_err(upstream)?;
        let handle: Option<String> = row.try_get("handle").map_err(upstream)?;
        topics.extend(owned_topics(&id, handle.as_deref()));
    }
    Ok(topics)
}

/// What one fan-out pass did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct FanOutReport {
    /// Outbox rows this pass claimed.
    pub handled: i64,
    /// Deliveries written — one per (endpoint, event) pair that wanted it.
    pub addressed: i64,
    /// Pairs skipped because an endpoint's filter did not name the type, or because the event is a
    /// seller's copy the version the endpoint is pinned to predates ([`pins::withholds`]).
    pub filtered: i64,
}

/// Turns committed outbox rows into addressed deliveries.
///
/// # The claim
///
/// Work is claimed by inserting `(endpoint_id, outbox_id)`, which is unique — the same discipline
/// `p_notify.done` uses. A conflict means another pass owns that pair, so this one skips it. Three
/// worker replicas produce one delivery per endpoint per event between them.
///
/// # The watermark
///
/// A pass looks at outbox rows newer than the newest one any delivery already references, so an
/// endpoint registered today does not receive a year of history on its first pass. That is the
/// behaviour an operator expects from a subscription and the opposite of what a naive "all rows
/// with no delivery" query would do.
///
/// A row can appear below the mark: its id is minted when the event is written, and another topic's
/// later event may commit first. So each endpoint also keeps the snapshot it was last addressed
/// under, and a pass takes the rows that snapshot could not see.
///
/// # The tenancy boundary
///
/// An endpoint is addressed only events on topics its account owns — see [`owned_topics`], which
/// carries the rule and the reason. This is not a filter applied to a global stream; it is why
/// there is no global stream to filter.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure — the transaction rolls back whole.
pub async fn fan_out(conn: &mut PgConnection, batch: i64) -> Result<FanOutReport> {
    let mut tx = sqlx::Acquire::begin(&mut *conn).await.map_err(upstream)?;

    // Live endpoints only. A disabled one is kept so an operator can see WHY their integration
    // stopped; it is not kept so that it silently accumulates a backlog.
    //
    // LEFT JOIN, not JOIN: an endpoint whose account row is missing still owns `account/{id}` and
    // `money/{id}`, and an inner join would quietly stop delivering to it instead — a webhook that
    // goes silent with no `disabled_at` and no failed delivery for anyone to point at.
    //
    // By id: replicas fanning out at once then take the `version_first_seen` row locks
    // (`sight`) in one order and cannot deadlock (spec 033).
    let endpoints = sqlx::query(
        "SELECT e.id, e.event_types, e.event_versions, e.since_outbox_id, e.account_id,
                e.workspace_id, e.seen::text AS seen, a.handle
           FROM p_webhooks.endpoint e
           LEFT JOIN account a ON a.id = e.account_id
          WHERE e.disabled_at IS NULL
          ORDER BY e.id",
    )
    .fetch_all(&mut *tx)
    .await
    .map_err(upstream)?;

    let mut report = FanOutReport::default();
    // The (type, version) pairs whose first sighting this pass has already recorded.
    let mut sighted: std::collections::HashSet<(String, u32)> = std::collections::HashSet::new();

    // PER ENDPOINT, and that is what matters. Selecting outbox rows with
    // `NOT EXISTS (SELECT 1 FROM delivery WHERE outbox_id = o.id)` would be a GLOBAL exclusion:
    // the moment one endpoint was addressed an event, every other endpoint would be permanently
    // unable to receive it. Two subscribers would divide the event stream between them at random,
    // which is the worst possible failure for a webhook: each integration works when tested alone
    // and silently loses half its events the day a second one is registered. A test whose two
    // endpoints must disagree pins it.
    //
    // The watermark is the endpoint's own highest delivered `outbox_id`. Outbox ids are ULIDs, so
    // lexicographic order IS time order, and `> watermark` means "events since I last heard" —
    // which is also why a freshly registered endpoint does not receive a year of history: its
    // watermark starts at the newest row rather than at nothing.
    for endpoint in &endpoints {
        let endpoint_id: String = endpoint.try_get("id").map_err(upstream)?;
        let wanted: Vec<String> = endpoint.try_get("event_types").map_err(upstream)?;
        let since: String = endpoint.try_get("since_outbox_id").map_err(upstream)?;
        let seen: Option<String> = endpoint.try_get("seen").map_err(upstream)?;
        let pinned = pins::from_json(
            &endpoint
                .try_get::<serde_json::Value, _>("event_versions")
                .map_err(upstream)?,
        );
        // The tenancy boundary, applied in the STATEMENT and not to the rows it returns. Filtering
        // afterwards reaches the same answer and is still wrong: the batch limit would be spent on
        // other people's rows, so a busy market would starve a quiet endpoint of its own events
        // while every pass reported itself hard at work.
        let topics = topics_of(&mut tx, endpoint).await?;

        let rows = page(
            &mut tx,
            Watermark {
                endpoint_id: &endpoint_id,
                since: &since,
                seen: seen.as_deref(),
            },
            batch,
            &topics,
            &wanted,
        )
        .await?;

        let mut withheld = false;
        for row in &rows {
            let outbox_id: String = row.try_get("id").map_err(upstream)?;
            let topic: String = row.try_get("topic").map_err(upstream)?;
            let event_type: String = row.try_get("event_type").map_err(upstream)?;
            let created_at: OffsetDateTime = row.try_get("created_at").map_err(upstream)?;
            let written = written_of(row)?;
            let late: bool = row.try_get("late").map_err(upstream)?;
            report.handled += 1;

            // Empty means all — see `register`.
            if !wanted.is_empty() && !wanted.iter().any(|want| want == &event_type) {
                report.filtered += 1;
                continue;
            }
            if sighted.insert((event_type.clone(), written)) {
                sight(&mut tx, &event_type, written, created_at).await?;
            }
            let post_version =
                post_version(&mut tx, &pinned, &event_type, written, created_at).await?;
            if pins::withholds(&topic, &event_type, post_version) {
                report.filtered += 1;
                withheld |= !late;
                continue;
            }
            let claimed = sqlx::query(
                "INSERT INTO p_webhooks.delivery
                     (id, endpoint_id, outbox_id, event_type, schema_version)
                 VALUES ($1, $2, $3, $4, $5)
                 ON CONFLICT (endpoint_id, outbox_id) DO NOTHING",
            )
            .bind(Ulid::new().to_string())
            .bind(&endpoint_id)
            .bind(&outbox_id)
            .bind(&event_type)
            .bind(post_version.and_then(|version| i32::try_from(version).ok()))
            .execute(&mut *tx)
            .await
            .map_err(upstream)?;
            if claimed.rows_affected() > 0 {
                report.addressed += 1;
            }
        }
        if withheld {
            pass_withheld(&mut tx, &endpoint_id, &rows).await?;
        }
        remember_seen(&mut tx, &endpoint_id, &rows, batch).await?;
    }

    tx.commit().await.map_err(upstream)?;
    if report.addressed > 0 {
        tracing::info!(
            handled = report.handled,
            addressed = report.addressed,
            filtered = report.filtered,
            "webhook fan-out"
        );
    }
    Ok(report)
}

/// The topics an endpoint is addressed.
///
/// A workspace endpoint (spec 034) owns what its accounts own; the table's CHECK makes "both" and
/// "neither" impossible, and "neither" would answer an empty topic list here.
async fn topics_of(
    conn: &mut PgConnection,
    endpoint: &sqlx::postgres::PgRow,
) -> Result<Vec<String>> {
    let account_id: Option<String> = endpoint.try_get("account_id").map_err(upstream)?;
    let workspace_id: Option<String> = endpoint.try_get("workspace_id").map_err(upstream)?;
    let handle: Option<String> = endpoint.try_get("handle").map_err(upstream)?;
    match (account_id.as_deref(), workspace_id.as_deref()) {
        (Some(account_id), _) => Ok(owned_topics(account_id, handle.as_deref())),
        (None, Some(workspace_id)) => workspace_topics(conn, workspace_id).await,
        (None, None) => Ok(Vec::new()),
    }
}

/// Where an endpoint's next page starts: its id, where it started listening, and the snapshot it was
/// last addressed under.
struct Watermark<'a> {
    endpoint_id: &'a str,
    since: &'a str,
    seen: Option<&'a str>,
}

/// How far below an endpoint's mark a late row is looked for. Far longer than any transaction that
/// writes an event, and short enough that a database restored from a dump, whose transactions are
/// numbered from the start again, does not post its history a second time.
const LATE_COMMIT: Duration = Duration::minutes(5);

/// The lowest id a late row may have at `now`.
fn late_from(now: OffsetDateTime) -> String {
    let millis = (now - LATE_COMMIT).unix_timestamp_nanos() / 1_000_000;
    Ulid::from_parts(u64::try_from(millis).unwrap_or(0), 0).to_string()
}

/// Keeps the snapshot a page was read under, once the endpoint has been handed everything it showed.
///
/// A full page leaves the older one in place: what it could not show yet is still to come, and the
/// rows that were handled have their delivery.
async fn remember_seen(
    conn: &mut PgConnection,
    endpoint_id: &str,
    rows: &[sqlx::postgres::PgRow],
    batch: i64,
) -> Result<()> {
    let Some(row) = rows.first() else {
        return Ok(());
    };
    if i64::try_from(rows.len()).unwrap_or(i64::MAX) >= batch {
        return Ok(());
    }
    let seen: String = row.try_get("seen").map_err(upstream)?;
    sqlx::query("UPDATE p_webhooks.endpoint SET seen = $2::pg_snapshot WHERE id = $1")
        .bind(endpoint_id)
        .bind(seen)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    Ok(())
}

/// The endpoint's next page: up to `batch` rows on `topics` of the `wanted` types (empty: all),
/// newer than its mark, oldest first, after the rows below it that committed late (`late`).
///
/// The mark is the endpoint's own high-water mark: the newest row it has a delivery for, or where it
/// started listening if it has none yet (or the end of a page that withheld a row — see
/// [`pass_withheld`]). NOT the beginning of history — see `register`.
async fn page(
    conn: &mut PgConnection,
    mark: Watermark<'_>,
    batch: i64,
    topics: &[String],
    wanted: &[String],
) -> Result<Vec<sqlx::postgres::PgRow>> {
    sqlx::query(
        "WITH mark AS (
            SELECT GREATEST(COALESCE(MAX(d.outbox_id), ''), $3) AS id
              FROM p_webhooks.delivery d WHERE d.endpoint_id = $1)
         SELECT o.id, o.topic, o.event_type, o.created_at,
                o.data->'schema_version' AS written, o.id <= mark.id AS late,
                pg_current_snapshot()::text AS seen
           FROM ever_now_outbox o, mark
          WHERE o.topic = ANY($4)
            AND (cardinality($5::TEXT[]) = 0 OR o.event_type = ANY($5))
            AND (o.id > mark.id
                 OR (o.id > $6 AND NOT pg_visible_in_snapshot(o.written_by, $7::pg_snapshot)
                     AND NOT EXISTS (
                       SELECT 1 FROM p_webhooks.delivery d
                        WHERE d.endpoint_id = $1 AND d.outbox_id = o.id)))
          ORDER BY late DESC, o.id
          LIMIT $2",
    )
    .bind(mark.endpoint_id)
    .bind(batch)
    .bind(mark.since)
    .bind(topics)
    // The endpoint's filter, in the STATEMENT. Applied to the page after the `LIMIT` it let an
    // endpoint that wants one type stall for good behind a page of types it does not want: the
    // watermark only moves when a delivery is written, so every pass re-read the same page.
    .bind(wanted)
    .bind(late_from(OffsetDateTime::now_utc()))
    .bind(mark.seen)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)
}

/// Moves an endpoint's mark to the end of a page in which a row was withheld.
///
/// The mark is the newest row the endpoint has a delivery for, and a withheld row writes none: a
/// page ending in one would be read, and counted, again by every pass — and a page of nothing else
/// would stall the endpoint for good, behind rows it will never be posted. Every row of the page
/// was handled in this pass (posted, withheld, or claimed by another pass), and every row before
/// its last that the endpoint could be posted is in it, so the endpoint's start moves to that row.
/// The page's late rows are older than the mark and do not move it.
async fn pass_withheld(
    conn: &mut PgConnection,
    endpoint_id: &str,
    rows: &[sqlx::postgres::PgRow],
) -> Result<()> {
    let mut last = String::new();
    for row in rows {
        if !row.try_get::<bool, _>("late").map_err(upstream)? {
            last = row.try_get("id").map_err(upstream)?;
        }
    }
    sqlx::query(
        "UPDATE p_webhooks.endpoint SET since_outbox_id = GREATEST(since_outbox_id, $2)
          WHERE id = $1",
    )
    .bind(endpoint_id)
    .bind(last)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// The version an outbox row says its body was written at; a row from before versions is 1.
fn written_of(row: &sqlx::postgres::PgRow) -> Result<u32> {
    Ok(row
        .try_get::<Option<serde_json::Value>, _>("written")
        .map_err(upstream)?
        .and_then(|version| version.as_u64())
        .and_then(|version| u32::try_from(version).ok())
        .unwrap_or(1))
}

/// The version an endpoint with `pinned` is posted an event of `event_type` written at `written` and
/// committed at `created_at`: its pin while the pin holds (see [`crate::pins`]), else `None`, the
/// body as written.
async fn post_version(
    conn: &mut PgConnection,
    pinned: &Pins,
    event_type: &str,
    written: u32,
    created_at: OffsetDateTime,
) -> Result<Option<u32>> {
    let Some(&pin) = pinned.get(event_type).filter(|&&pin| pin < written) else {
        return Ok(None);
    };
    let first_newer = first_newer(conn, event_type, pin)
        .await?
        .unwrap_or(created_at);
    Ok(pins::holds(pin, written, created_at, first_newer).then_some(pin))
}

/// Records that a row of `event_type` written at `version` and committed at `created_at` was
/// addressed — keeping the earliest such commit (see [`crate::pins`]).
async fn sight(
    conn: &mut PgConnection,
    event_type: &str,
    version: u32,
    created_at: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO p_webhooks.version_first_seen (event_type, version, first_seen_at)
         VALUES ($1, $2, $3)
         ON CONFLICT (event_type, version) DO UPDATE SET first_seen_at = EXCLUDED.first_seen_at
          WHERE EXCLUDED.first_seen_at < p_webhooks.version_first_seen.first_seen_at",
    )
    .bind(event_type)
    .bind(i32::try_from(version).unwrap_or(i32::MAX))
    .bind(created_at)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// When a version of `event_type` newer than `pinned` was first written, as far as the fan-out has
/// seen.
async fn first_newer(
    conn: &mut PgConnection,
    event_type: &str,
    pinned: u32,
) -> Result<Option<OffsetDateTime>> {
    sqlx::query_scalar(
        "SELECT MIN(first_seen_at) FROM p_webhooks.version_first_seen
          WHERE event_type = $1 AND version > $2",
    )
    .bind(event_type)
    .bind(i32::try_from(pinned).unwrap_or(i32::MAX))
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)
}

/// One delivery the sender should attempt, with everything it needs to sign and post.
#[derive(Debug, Clone)]
pub struct Due {
    /// The delivery id — also the `webhook-id` header and part of the signed content.
    pub id: String,
    /// Where to post.
    pub url: String,
    /// The endpoint's signing secret.
    pub secret: String,
    /// The outbox row's ULID — the event's own id, the body's `id` (spec 033 FR-001).
    pub outbox_id: String,
    /// When the event was committed — the body's `timestamp`.
    pub created_at: OffsetDateTime,
    /// The event type, for the body.
    pub event_type: String,
    /// The event's facts, as written.
    pub data: serde_json::Value,
    /// The version this delivery is posted at, decided when it was addressed; `None` posts `data`
    /// as written.
    pub post_version: Option<u32>,
    /// How many attempts have already been made.
    pub attempts: i32,
}

/// The body a delivery posts: `{id, type, timestamp, data}` (spec 033 FR-001).
///
/// # Two ids, and which one a consumer dedupes on
///
/// `webhook-id`, the header, is the DELIVERY: one per endpoint per event, which is what the
/// signature binds and what a Standard Webhooks library checks. `id`, in the body, is the EVENT —
/// the outbox row's ULID, the same on every attempt, on every endpoint that receives it and on the
/// `/v1/events` item that replays it. A workspace with two endpoints, or a receiver that also walks
/// the replay after an outage, acts once per fact only by deduping on the body's `id`.
///
/// # Why `timestamp` is the commit and not the attempt
///
/// With the attempt's clock, the sixth retry of one fact would carry a different body from the
/// first, and a receiver ordering by it would put a ten-hour-old sale after this morning's. The
/// attempt's time is in the signed `webhook-timestamp` header, where the tolerance check needs it;
/// the body says when the thing HAPPENED, and is byte-identical on every attempt.
///
/// # The shape is the delivery's
///
/// An endpoint pinned to an older version of the type is posted that version's shape while the
/// overlap lasts (spec 033 FR-002, [`crate::pins`]). Which version was decided when the delivery
/// was addressed and is stored on it, so every attempt is the same bytes.
#[must_use]
pub fn envelope(due: &Due) -> String {
    envelope_with(CATALOGUE, due)
}

/// [`envelope`] against a given catalogue — the real one in production, a fixture one in a test
/// that needs a version this product has not published yet.
#[must_use]
pub fn envelope_with(catalogue: &[crate::catalogue::Entry], due: &Due) -> String {
    let pinned = due
        .post_version
        .and_then(|version| pins::convert(catalogue, &due.event_type, &due.data, version));
    event_body(
        &due.outbox_id,
        &due.event_type,
        due.created_at,
        pinned.as_ref().unwrap_or(&due.data),
    )
    .to_string()
}

/// One event as an endpoint receives it, and as `/v1/events` and `/v1/seller-workspace/events`
/// replay it — one function, so a pushed body and a pulled item cannot drift apart.
#[must_use]
pub fn event_body(
    outbox_id: &str,
    event_type: &str,
    created_at: OffsetDateTime,
    data: &serde_json::Value,
) -> serde_json::Value {
    serde_json::json!({
        "id": outbox_id,
        "type": event_type,
        "timestamp": created_at.unix_timestamp(),
        "data": data,
    })
}

/// The deliveries whose time has come, oldest first.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn due(conn: &mut PgConnection, now: OffsetDateTime, limit: i64) -> Result<Vec<Due>> {
    let rows = sqlx::query(
        "SELECT d.id, d.event_type, d.attempts, d.schema_version, e.url, e.secret, o.data,
                o.id AS outbox_id, o.created_at
           FROM p_webhooks.delivery d
           JOIN p_webhooks.endpoint e ON e.id = d.endpoint_id
           JOIN ever_now_outbox o ON o.id = d.outbox_id
          WHERE d.delivered_at IS NULL
            AND d.gave_up_at IS NULL
            AND e.disabled_at IS NULL
            AND d.next_at <= $1
          ORDER BY d.next_at
          LIMIT $2",
    )
    .bind(now)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;

    rows.into_iter()
        .map(|row| {
            Ok(Due {
                id: row.try_get("id").map_err(upstream)?,
                url: row.try_get("url").map_err(upstream)?,
                secret: row.try_get("secret").map_err(upstream)?,
                outbox_id: row.try_get("outbox_id").map_err(upstream)?,
                created_at: row.try_get("created_at").map_err(upstream)?,
                event_type: row.try_get("event_type").map_err(upstream)?,
                data: row.try_get("data").map_err(upstream)?,
                post_version: row
                    .try_get::<Option<i32>, _>("schema_version")
                    .map_err(upstream)?
                    .and_then(|version| u32::try_from(version).ok()),
                attempts: row.try_get("attempts").map_err(upstream)?,
            })
        })
        .collect()
}

/// Records a delivered attempt.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn mark_delivered(
    conn: &mut PgConnection,
    delivery_id: &str,
    status: i32,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        "UPDATE p_webhooks.delivery
            SET delivered_at = $2, attempts = attempts + 1, last_status = $3, last_error = NULL
          WHERE id = $1",
    )
    .bind(delivery_id)
    .bind(now)
    .bind(status)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Records a failed attempt and schedules the next one, or gives up when the ladder is spent.
///
/// Returns `true` when this was the last attempt — the caller uses that to count consecutive
/// give-ups towards disabling the endpoint.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn mark_failed(
    conn: &mut PgConnection,
    delivery_id: &str,
    status: Option<i32>,
    error: &str,
    now: OffsetDateTime,
) -> Result<bool> {
    let row = sqlx::query("SELECT attempts FROM p_webhooks.delivery WHERE id = $1")
        .bind(delivery_id)
        .fetch_one(&mut *conn)
        .await
        .map_err(upstream)?;
    let attempts: i32 = row.try_get("attempts").map_err(upstream)?;
    let made = usize::try_from(attempts)
        .unwrap_or(usize::MAX)
        .saturating_add(1);

    // Two statements rather than one with a CASE: the give-up branch writes a different column,
    // and a single UPDATE that set `next_at` OR `gave_up_at` from the same expression is how a
    // spent delivery ends up scheduled for a ninth attempt.
    if let Some(next) = crate::ladder::next_attempt_at(made, now) {
        sqlx::query(
            "UPDATE p_webhooks.delivery
                SET attempts = attempts + 1, next_at = $2, last_status = $3, last_error = $4
              WHERE id = $1",
        )
        .bind(delivery_id)
        .bind(next)
        .bind(status)
        .bind(error)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
        return Ok(false);
    }
    sqlx::query(
        "UPDATE p_webhooks.delivery
            SET attempts = attempts + 1, gave_up_at = $2, last_status = $3, last_error = $4
          WHERE id = $1",
    )
    .bind(delivery_id)
    .bind(now)
    .bind(status)
    .bind(error)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(true)
}

/// Disables an endpoint whose last [`crate::ladder::DISABLE_AFTER_CONSECUTIVE`] deliveries all gave
/// up, and reports whether it did.
///
/// # Why consecutive, and why it is counted here rather than in the sender
///
/// One bad payload is not a broken integration. Disabling on a single give-up would take an
/// operator's whole pipeline down over one event their server happened to choke on — so the rule is
/// five in a row, which is a host that is down or a URL that has moved.
///
/// Counted from the ledger rather than from a running total in the sender, because a worker that
/// restarts mid-run would lose a counter and a worker that is one of three would only ever see its
/// own share of the failures. The rows are the truth; anything else is a cache of them.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn disable_if_exhausted(conn: &mut PgConnection, endpoint_id: &str) -> Result<bool> {
    let rows = sqlx::query(
        "SELECT gave_up_at IS NOT NULL AS dead
           FROM p_webhooks.delivery
          WHERE endpoint_id = $1 AND (delivered_at IS NOT NULL OR gave_up_at IS NOT NULL)
          ORDER BY COALESCE(delivered_at, gave_up_at) DESC
          LIMIT $2",
    )
    .bind(endpoint_id)
    .bind(crate::ladder::DISABLE_AFTER_CONSECUTIVE)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;

    // Fewer settled deliveries than the threshold is not yet a pattern — a brand-new endpoint whose
    // first delivery failed has not proved anything about the endpoint.
    if rows.len() < usize::try_from(crate::ladder::DISABLE_AFTER_CONSECUTIVE).unwrap_or(usize::MAX)
    {
        return Ok(false);
    }
    let all_dead = rows
        .iter()
        .all(|row| row.try_get::<bool, _>("dead").unwrap_or(false));
    if !all_dead {
        return Ok(false);
    }
    let updated = sqlx::query(
        "UPDATE p_webhooks.endpoint SET disabled_at = now()
          WHERE id = $1 AND disabled_at IS NULL",
    )
    .bind(endpoint_id)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(updated.rows_affected() > 0)
}

/// The endpoint a delivery belongs to.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn endpoint_of(conn: &mut PgConnection, delivery_id: &str) -> Result<Option<String>> {
    let row = sqlx::query("SELECT endpoint_id FROM p_webhooks.delivery WHERE id = $1")
        .bind(delivery_id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(upstream)?;
    row.map(|row| row.try_get("endpoint_id").map_err(upstream))
        .transpose()
}

/// The two rules that decide where a signed payload may go and whose events it may carry.
///
/// Both are pure, and both are the kind of rule that is wrong in a way a passing integration test
/// never notices: a delivery to the right place proves nothing about what the *wrong* place would
/// have been allowed. So the adversarial cases are here, beside the functions, where they cost a
/// millisecond and no database.
#[cfg(test)]
mod tests {
    use super::{is_deliverable_url, owned_topics};

    #[test]
    fn it_allows_https_and_loopback_http_and_refuses_the_rest() {
        assert!(is_deliverable_url("https://hooks.example.test/ever_now"));
        assert!(is_deliverable_url("http://127.0.0.1:8899/hook"));
        assert!(is_deliverable_url("http://localhost:8899/hook"));
        assert!(is_deliverable_url("http://[::1]:8899/hook"));

        // The control the exception exists to survive: a host that merely STARTS with the loopback
        // address is somebody else's machine, and a prefix test would have sent them a signed
        // payload in the clear while passing every test above.
        assert!(
            !is_deliverable_url("http://127.0.0.1.evil.test/hook"),
            "a host that only starts with 127.0.0.1 was treated as loopback"
        );
        assert!(
            !is_deliverable_url("http://localhost.evil.test/hook"),
            "a host that only starts with localhost was treated as loopback"
        );
        // Userinfo is the other way to make a URL read as loopback to a human: everything before
        // the `@` is a credential, and the host is what follows it.
        assert!(
            !is_deliverable_url("http://127.0.0.1@evil.test/hook"),
            "userinfo shaped like loopback was read as the host"
        );
        assert!(!is_deliverable_url("http://hooks.example.test/ever_now"));
        assert!(!is_deliverable_url("/relative/path"));
        assert!(!is_deliverable_url("ftp://hooks.example.test/ever_now"));
        assert!(!is_deliverable_url(""));
    }

    #[test]
    fn owned_topics_name_the_account_and_nobody_else() {
        let mine = owned_topics("acct_1", Some("maria"));
        assert!(mine.contains(&"account/acct_1".to_owned()));
        assert!(mine.contains(&"money/acct_1".to_owned()));
        assert!(mine.contains(&"seller/maria".to_owned()));

        // The whole point: another account's market is not in the list, so the fan-out's `= ANY`
        // cannot match it however many events it holds.
        assert!(!mine.contains(&"seller/jonas".to_owned()));
        assert!(!mine.contains(&"account/acct_2".to_owned()));
        // Public aggregates belong to nobody, and an unclassified topic is refused by absence.
        assert!(!mine.iter().any(|topic| topic.starts_with("tag:")));
        assert!(!mine.iter().any(|topic| topic.starts_with("boards/")));
        assert!(!mine.iter().any(|topic| topic.starts_with("slot/")));

        // A buyer has no handle, and an empty string is what a careless read of a NULL column
        // becomes — `seller/` would be a topic prefix matching nothing today and something the
        // day somebody publishes on a bare one.
        let buyer = owned_topics("acct_2", None);
        assert_eq!(buyer, vec!["account/acct_2", "money/acct_2"]);
        assert_eq!(owned_topics("acct_2", Some("")), buyer);
    }
}
