// SPDX-License-Identifier: Apache-2.0
//! `ever_now_rail_call` — the record that a booked money movement owes, or has had, a rail call.
//!
//! # Why a movement needs a row of its own, beside the job that carries it
//!
//! A job row answers "is there work queued". It cannot answer the question that matters during an
//! incident: **did money move at the rail, and if so what is it called there?** A worker that dies
//! between the network call and the transaction that records its answer leaves a job that looks
//! exactly like one that never ran. This table makes the difference a stored fact — the row is
//! written and *committed before* the call, so an unanswered movement is `in_flight` and queryable
//! rather than inferred from silence.
//!
//! It is also the index a webhook arrives against: a rail hands back its own handle and nothing
//! else, and [`by_rail_ref`] is what turns that handle into the movement, the plugin and the
//! ledger entry it belongs to.
//!
//! # This table is a deliberate bridge, not a destination
//!
//! `MoneyCommand` identifies payers and rail objects with bare `String`s where it should carry
//! `AccountId` and `RailRef`. Migrating that vocabulary is the
//! larger, correct fix and touches every plugin. Keying this table on the string composition the
//! ledger already uses lets the rail seam land without that migration blocking it, and without
//! pretending the migration is done.

use sqlx::{PgConnection, Row};

use crate::error::{DbError, DbResult};

/// A movement is at the rail and nobody has answered yet.
pub const STATE_IN_FLIGHT: &str = "in_flight";
/// A movement is owed but not yet attemptable: the movement it is built on has not resolved.
///
/// Kept distinct from [`STATE_IN_FLIGHT`] because the operator's question during an incident is
/// "how much money is at the rail unaccounted for", and a refund still waiting for its capture is
/// not part of that number. Conflating the two inflates it with movements that never left.
pub const STATE_WAITING: &str = "waiting";
/// The rail did what was asked.
pub const STATE_SUCCEEDED: &str = "succeeded";
/// The payer's instrument said no. Terminal, and **not** an error the queue should retry.
pub const STATE_DECLINED: &str = "declined";
/// The request cannot succeed as posed. Terminal.
pub const STATE_FAILED_PERMANENT: &str = "failed_permanent";
/// Automated retries are exhausted; the movement needs an operator and is not in flight.
pub const STATE_PARKED: &str = "parked";
/// The movement exists **only inside a seeded corpus**. No provider ever saw it, and none ever
/// will. Terminal.
///
/// # Why this is a state of its own and not `succeeded`
///
/// `seed-market` builds a marketplace-shaped database — listings, rounds, bids, slots and the
/// ledger entries behind every cent — by posting entries directly rather than by driving the live
/// flow. Its open auctions carry a real `money.hold` entry and a real `auction.close` job, so the
/// worker eventually closes them through the live path and dispatches the winner's capture. That
/// capture names a hold **no rail has ever heard of**, so on the real Stripe test rail every seeded
/// close retried and then PARKED — correct D95 §Q17 behaviour on data that can never settle, and
/// operator noise every seeded environment inherited.
///
/// Recording the seeded hold as `succeeded` would have removed the noise and told a lie: a report
/// asking "what has reached the rail" would count synthetic money, which is precisely what D95
/// forbids. A distinct terminal state is the honest answer — it is **never** `succeeded`, so no
/// reader that counts real movements picks it up, and it is a single word that says why. Its
/// handle carries [`SEED_HANDLE_PREFIX`] as a second, independent marker: a state and a handle
/// shape must BOTH say "seeded" before the dispatcher will settle a movement without a provider
/// call.
pub const STATE_SEEDED: &str = "seeded";

/// The prefix on every synthetic rail handle a seeded movement carries.
///
/// Chosen so it cannot be mistaken for a provider handle by a human or by a pattern match: Stripe's
/// are `pi_…`, `ch_…`, `re_…`, `tr_…`, `po_…`, and none of them contains a colon. Recorded in the
/// `rail_ref` column, which is the column an operator reads and the column
/// [`by_rail_ref`] resolves webhooks through — so a stray real webhook can never be attributed to
/// seeded money, and seeded money can never be printed in a report as a provider reference.
pub const SEED_HANDLE_PREFIX: &str = "seed:";

/// Whether a rail handle is one this codebase minted for a seeded corpus.
///
/// The dispatcher requires this **and** [`STATE_SEEDED`] before it will settle a dependent movement
/// without calling the provider. Two independent facts rather than one: a single mis-set column
/// must not be able to turn a real movement into a free settlement.
#[must_use]
pub fn is_seed_handle(rail_ref: &str) -> bool {
    rail_ref.starts_with(SEED_HANDLE_PREFIX)
}

/// The synthetic handle a seeded movement is recorded under.
///
/// Derived from the ledger entry's ULID, so it is unique across the corpus — [`by_rail_ref`]
/// refuses an ambiguous handle rather than guessing, and a seeded corpus that minted one handle
/// twice would turn that refusal into a real failure.
#[must_use]
pub fn seed_handle(entry_ulid: &str) -> String {
    format!("{SEED_HANDLE_PREFIX}{entry_ulid}")
}

/// Result of atomically claiming the one terminal resolution a rail movement may have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolutionClaim {
    /// This transaction owns the first terminal resolution and may post it.
    Won,
    /// The identical fact was already committed; no second ledger entry is needed.
    Replay,
    /// A different terminal fact already won and this one must not post.
    Conflict {
        /// The resolution already committed for the movement.
        existing: String,
    },
}

/// One movement's rail call, as recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RailCallRow {
    /// `{entry_kind}|{plugin}:{reference}` — see the migration for why both halves are needed.
    pub movement_key: String,
    /// The ledger entry this call discharges.
    pub entry_id: i64,
    /// The entry's ULID: the rail-facing idempotency key, opaque and stable across replay.
    pub entry_ulid: String,
    /// `authorize` | `capture` | `release` | `refund` | `transfer` | `payout`.
    pub op: String,
    /// The rail this movement is bound for.
    pub rail: String,
    /// The plugin that proposed the movement, and under whose identity its outcome must post.
    pub plugin: String,
    /// The originating `MoneyCommand`, verbatim — what a webhook needs and does not carry.
    pub command: serde_json::Value,
    /// One of the `STATE_*` constants in this module.
    pub state: String,
    /// The rail's own handle, once it has answered.
    pub rail_ref: Option<String>,
    /// How many times a worker has begun this call.
    pub attempts: i32,
    /// The last thing that went wrong, for the operator.
    pub last_error: Option<String>,
}

fn parse(row: &sqlx::postgres::PgRow) -> DbResult<RailCallRow> {
    Ok(RailCallRow {
        movement_key: row.try_get("movement_key").map_err(DbError::sql)?,
        entry_id: row.try_get("entry_id").map_err(DbError::sql)?,
        entry_ulid: row.try_get("entry_ulid").map_err(DbError::sql)?,
        op: row.try_get("op").map_err(DbError::sql)?,
        rail: row.try_get("rail").map_err(DbError::sql)?,
        plugin: row.try_get("plugin").map_err(DbError::sql)?,
        command: row.try_get("command").map_err(DbError::sql)?,
        state: row.try_get("state").map_err(DbError::sql)?,
        rail_ref: row.try_get("rail_ref").map_err(DbError::sql)?,
        attempts: row.try_get("attempts").map_err(DbError::sql)?,
        last_error: row.try_get("last_error").map_err(DbError::sql)?,
    })
}

/// The movement key both halves of the system compose, in one place.
///
/// A format string repeated at the writer and the reader is a format string that drifts, and the
/// failure mode of drift here is a prerequisite lookup that silently finds nothing — which the
/// dispatcher would read as "the capture has not happened yet" and retry until it gave up.
#[must_use]
pub fn movement_key(entry_kind: &str, qualified_reference: &str) -> String {
    format!("{entry_kind}|{qualified_reference}")
}

/// Everything a movement's first attempt needs to record about itself.
///
/// Grouped rather than passed as nine parameters: the four adjacent `&str`s (`op`, `rail`,
/// `plugin`, `idempotency_key`) are exactly the shape where a caller silently transposes two and
/// nothing complains until a rail is asked to authorise against the wrong namespace.
#[derive(Debug, Clone, Copy)]
pub struct NewRailCall<'a> {
    /// `{entry_kind}|{plugin}:{reference}`.
    pub movement_key: &'a str,
    /// The ledger entry this call discharges.
    pub entry_id: i64,
    /// The entry's ULID — sent to the rail as its idempotency key.
    pub entry_ulid: &'a str,
    /// `RailOp::as_str`.
    pub op: &'a str,
    /// The rail this movement is bound for.
    pub rail: &'a str,
    /// The plugin that proposed the movement.
    pub plugin: &'a str,
    /// The originating command, so a webhook can be resolved without it.
    pub command: &'a serde_json::Value,
    /// Exactly what will be sent as the rail's idempotency key.
    pub idempotency_key: &'a str,
}

/// The columns every read of this table returns, in one place so two queries cannot disagree.
///
/// A macro rather than a `const`, because `sqlx::query` deliberately refuses a runtime-built
/// string — dynamic SQL is how injections get written — and a macro expands to a literal, keeping
/// both properties: one definition, and every query still a compile-time constant.
macro_rules! columns {
    () => {
        "movement_key, entry_id, entry_ulid, op, rail, plugin, command, state, rail_ref, \
         attempts, last_error"
    };
}

/// Records that a movement is about to be attempted, and returns the row as it now stands.
///
/// Called in its **own committed transaction before the network call**, so the in-flight fact
/// survives the worker that wrote it.
///
/// On a repeat attempt the row is kept — `entry_ulid`, `idempotency_key` and `command` are never
/// rewritten, because the whole safety of a retry rests on the rail seeing the same key with the
/// same parameters it saw last time — and only `attempts`, `state` and `updated_at` move.
///
/// # Errors
/// [`DbError::Sql`] if the upsert fails.
pub async fn begin(conn: &mut PgConnection, call: NewRailCall<'_>) -> DbResult<RailCallRow> {
    let row = sqlx::query(concat!(
        "INSERT INTO ever_now_rail_call
             (movement_key, entry_id, entry_ulid, op, rail, plugin, command, state,
              idempotency_key, attempts)
         VALUES ($1, $2, $3, $4, $5, $6, $7, 'in_flight', $8, 1)
         ON CONFLICT (movement_key) DO UPDATE
             SET attempts   = ever_now_rail_call.attempts + 1,
                 state      = 'in_flight',
                 updated_at = now()
         RETURNING ",
        columns!()
    ))
    .bind(call.movement_key)
    .bind(call.entry_id)
    .bind(call.entry_ulid)
    .bind(call.op)
    .bind(call.rail)
    .bind(call.plugin)
    .bind(call.command)
    .bind(call.idempotency_key)
    .fetch_one(&mut *conn)
    .await
    .map_err(DbError::sql)?;
    parse(&row)
}

/// One movement that exists only inside a seeded corpus.
///
/// The same shape as [`NewRailCall`] minus `idempotency_key`: nothing was ever sent, so there is no
/// key that "was sent" to record, and [`record_seeded`] derives a synthetic one rather than letting
/// a caller invent a plausible-looking real one.
#[derive(Debug, Clone, Copy)]
pub struct SeededCall<'a> {
    /// `{entry_kind}|{plugin}:{reference}` — composed with [`movement_key`], as everywhere else.
    pub movement_key: &'a str,
    /// The ledger entry this synthetic movement stands for.
    pub entry_id: i64,
    /// That entry's ULID. The seed handle is derived from it.
    pub entry_ulid: &'a str,
    /// `RailOp::as_str` for the command that would have been sent.
    pub op: &'a str,
    /// The rail the seeded entry was booked against.
    pub rail: &'a str,
    /// The plugin whose reference namespace the movement belongs to.
    pub plugin: &'a str,
    /// The `MoneyCommand` the live flow would have proposed, verbatim.
    pub command: &'a serde_json::Value,
}

/// Records movements that exist only inside a seeded corpus, so their dependents can settle
/// **within** the corpus instead of being dispatched at a provider that has never heard of them.
///
/// # `ON CONFLICT DO NOTHING` is the whole safety argument
///
/// [`STATE_SEEDED`] is what lets the dispatcher complete a dependent movement with no provider
/// call. If a seed run could *overwrite* an existing row, seeding a database that holds real
/// movements would relabel real money as synthetic and every dependent capture, refund and transfer
/// behind it would silently settle for free. It cannot: this only ever inserts rows that are not
/// there.
///
/// # This is the only writer that can ORIGINATE the state
///
/// It is not the only writer of it. The dispatcher's own seeded arm records the *dependent*
/// movement as [`STATE_SEEDED`] through [`finish`], so that a movement built on it in turn — an
/// outbid leader's release, a refund — takes the same arm instead of parking one hop later. That
/// write is reachable only for a movement whose prerequisite already carries this state **and** a
/// [`SEED_HANDLE_PREFIX`] handle, so it can only ever propagate a seeded fact along a chain this
/// function started. Minting the first link is what nothing else in the codebase can do, and that
/// is the property the safety argument actually rests on.
///
/// Returns how many rows were actually inserted — a rerun of an idempotent seed inserts none, which
/// is the same "already present" answer the ledger gives it one tier down.
///
/// # Errors
/// [`DbError::Sql`] if the insert fails.
pub async fn record_seeded(conn: &mut PgConnection, calls: &[SeededCall<'_>]) -> DbResult<u64> {
    if calls.is_empty() {
        return Ok(0);
    }
    let keys: Vec<&str> = calls.iter().map(|call| call.movement_key).collect();
    let entry_ids: Vec<i64> = calls.iter().map(|call| call.entry_id).collect();
    let ulids: Vec<&str> = calls.iter().map(|call| call.entry_ulid).collect();
    let ops: Vec<&str> = calls.iter().map(|call| call.op).collect();
    let rails: Vec<&str> = calls.iter().map(|call| call.rail).collect();
    let plugins: Vec<&str> = calls.iter().map(|call| call.plugin).collect();
    let commands: Vec<serde_json::Value> = calls.iter().map(|call| call.command.clone()).collect();
    let handles: Vec<String> = calls
        .iter()
        .map(|call| seed_handle(call.entry_ulid))
        .collect();

    let done = sqlx::query(
        "INSERT INTO ever_now_rail_call
             (movement_key, entry_id, entry_ulid, op, rail, plugin, command, state,
              rail_ref, idempotency_key, attempts, last_error)
         SELECT k, e, u, o, r, p, c, 'seeded', h, h, 0,
                'seeded corpus: this movement exists only in seed data and no provider has ever \
                 seen it. It is terminal, it is not a rail success, and nothing will attempt it.'
         FROM UNNEST($1::text[], $2::bigint[], $3::text[], $4::text[], $5::text[], $6::text[],
                     $7::jsonb[], $8::text[]) AS t(k, e, u, o, r, p, c, h)
         ON CONFLICT (movement_key) DO NOTHING",
    )
    .bind(&keys)
    .bind(&entry_ids)
    .bind(&ulids)
    .bind(&ops)
    .bind(&rails)
    .bind(&plugins)
    .bind(&commands)
    .bind(&handles)
    .execute(&mut *conn)
    .await
    .map_err(DbError::sql)?
    .rows_affected();
    Ok(done)
}

/// Counts movements that exist only inside a seeded corpus.
///
/// # Why this exists beside [`crate::parked_job_count`]
///
/// D95 §Q17 lets a retry be made terminal **only if the terminal state is itself observable**.
/// PARKED earns that with a standing count the worker reports at boot and whenever it changes, so
/// stopped money work is visible on an otherwise idle, green queue. [`STATE_SEEDED`] had no
/// equivalent: settling within the corpus completes the job exactly as a real success does, so
/// `ever_now_job` cannot tell a synthetic capture from a genuine one and the only distinguishing fact
/// lives in this table's `state` column. The evidence was a single INFO line at the instant of
/// settlement — gone from a log buffer minutes later, and absent entirely for an operator who
/// attaches to a corpus somebody else seeded.
///
/// So this is the standing answer to "how much of what this database calls settled money never
/// touched a provider". A non-zero count is not an alarm — a seeded environment is *supposed* to
/// report one — it is the fact that stops a synthetic corpus being mistaken for a live one.
///
/// # Errors
/// [`DbError::Sql`] if the count cannot be read.
pub async fn seeded_call_count(conn: &mut PgConnection) -> DbResult<i64> {
    sqlx::query_scalar("SELECT COUNT(*)::bigint FROM ever_now_rail_call WHERE state = $1")
        .bind(STATE_SEEDED)
        .fetch_one(&mut *conn)
        .await
        .map_err(DbError::sql)
}

/// Pins the receiving position a transfer or payout is sent to on its first attempt, and answers
/// the pinned one (spec 034 FR-029).
///
/// A retry re-presents the movement under the same rail idempotency key, so it must name the same
/// destination. A route changed between attempts would otherwise send a request the rail refuses as
/// a different one — read as definitive, compensated, and the seller booked as unpaid while the
/// first attempt's money had already arrived. `COALESCE` keeps the first position written.
///
/// # Errors
/// [`DbError`] on storage failure, or when no call is recorded under `movement_key`.
pub async fn pin_payee_position(
    conn: &mut PgConnection,
    movement_key: &str,
    position: &str,
) -> DbResult<String> {
    sqlx::query_scalar(
        "UPDATE ever_now_rail_call SET payee_position = COALESCE(payee_position, $2)
          WHERE movement_key = $1
      RETURNING payee_position",
    )
    .bind(movement_key)
    .bind(position)
    .fetch_one(&mut *conn)
    .await
    .map_err(DbError::sql)
}

/// Reads one movement, if it has ever been attempted.
///
/// # Errors
/// [`DbError::Sql`] if the query fails.
pub async fn find(conn: &mut PgConnection, movement_key: &str) -> DbResult<Option<RailCallRow>> {
    let row = sqlx::query(concat!(
        "SELECT ",
        columns!(),
        " FROM ever_now_rail_call WHERE movement_key = $1"
    ))
    .bind(movement_key)
    .fetch_optional(&mut *conn)
    .await
    .map_err(DbError::sql)?;
    row.as_ref().map(parse).transpose()
}

/// [`find`], holding the row `FOR SHARE` until the transaction ends: a dependent movement's phase
/// one reads its prerequisite this way, so a writer that must decide against it (a late decline
/// of the capture a refund is built on) waits until the dependent is recorded, and vice versa.
///
/// # Errors
/// [`DbError`] on storage failure.
pub async fn find_for_share(
    conn: &mut PgConnection,
    movement_key: &str,
) -> DbResult<Option<RailCallRow>> {
    let row = sqlx::query(concat!(
        "SELECT ",
        columns!(),
        " FROM ever_now_rail_call WHERE movement_key = $1 FOR SHARE"
    ))
    .bind(movement_key)
    .fetch_optional(&mut *conn)
    .await
    .map_err(DbError::sql)?;
    row.as_ref().map(parse).transpose()
}

/// [`find`], holding the row `FOR UPDATE` until the transaction ends.
///
/// # Errors
/// [`DbError`] on storage failure.
pub async fn find_for_update(
    conn: &mut PgConnection,
    movement_key: &str,
) -> DbResult<Option<RailCallRow>> {
    let row = sqlx::query(concat!(
        "SELECT ",
        columns!(),
        " FROM ever_now_rail_call WHERE movement_key = $1 FOR UPDATE"
    ))
    .bind(movement_key)
    .fetch_optional(&mut *conn)
    .await
    .map_err(DbError::sql)?;
    row.as_ref().map(parse).transpose()
}

/// The state→position map, as a pure function over the two stored columns.
///
/// Split out of [`position`] so it can be tested exhaustively without a database, which is not a
/// convenience: this is the map every money sentence in the product is a function of, and three of
/// its outcomes are unreachable from a `ever_now_rail_call` row this build can write. `resolution_kind`
/// carries a `CHECK` allowing only `refund_settled` / `refund_failed`, so the "a kind this build
/// does not recognise" arm cannot be driven through Postgres at all; `declined` and
/// `failed_permanent` are written only by the worker's terminal paths. A mutation test proved the
/// consequence: flipping the terminal-failure arm to `Accepted` — which makes a *declined* refund
/// render as **"a refund of $X is on its way back to the card you paid with"** — left the entire
/// workspace green. The map is worth more than the query around it, so it is tested on its own.
///
/// A resolution wins over the state: a refund whose call `succeeded` and which the rail later
/// reported as `refund_failed` is [`MoneyPosition::Failed`], not accepted. The terminal fact is
/// the later one, and it is the one the buyer is living with.
#[must_use]
pub fn position_of(state: &str, resolution: Option<&str>) -> ever_now_core::MoneyPosition {
    use ever_now_core::MoneyPosition;

    match resolution {
        Some("refund_settled") => MoneyPosition::Settled,
        Some("refund_failed") => MoneyPosition::Failed,
        // A resolution this build does not recognise is NOT nothing: the row has a terminal fact
        // and this code cannot word it. In flight is the honest floor — it never claims arrival.
        Some(_) => MoneyPosition::InFlight,
        None => match state {
            STATE_SUCCEEDED => MoneyPosition::Accepted,
            STATE_DECLINED | STATE_FAILED_PERMANENT | STATE_PARKED => MoneyPosition::Failed,
            // `in_flight`, `waiting`, and anything a later migration adds that this build has
            // not learnt yet. An unrecognised state is NOT an absence — the movement exists and
            // something is happening to it — and in flight is the floor that claims no arrival.
            _ => MoneyPosition::InFlight,
        },
    }
}

/// Where a movement stands, as one value a surface may safely word.
///
/// The whole point of this function is that a caller CANNOT get the answer without asking the
/// database. `MoneyPosition::line` is a total function over the result, so there is no path from
/// "I know which lane ran" to a sentence about where the money is — the sentence needs this row,
/// and a movement with no row here is [`MoneyPosition::Unknown`] rather than an absence a caller
/// can quietly read as success.
///
/// The mapping itself is [`position_of`]; this function is the read that feeds it. `tests/
/// rail_calls.rs` proves the read actually carries both columns through — a query that dropped
/// `resolution_kind` would be invisible to the pure tests.
///
/// # Errors
/// [`DbError::Sql`] if the query fails.
pub async fn position(
    conn: &mut PgConnection,
    movement_key: &str,
) -> DbResult<ever_now_core::MoneyPosition> {
    use ever_now_core::MoneyPosition;

    let row = sqlx::query(
        "SELECT state, resolution_kind FROM ever_now_rail_call WHERE movement_key = $1",
    )
    .bind(movement_key)
    .fetch_optional(&mut *conn)
    .await
    .map_err(DbError::sql)?;
    let Some(row) = row else {
        return Ok(MoneyPosition::Unknown);
    };
    let state: String = row.try_get("state").map_err(DbError::sql)?;
    let resolution: Option<String> = row.try_get("resolution_kind").map_err(DbError::sql)?;
    Ok(position_of(&state, resolution.as_deref()))
}

/// Finds the movement a rail's own handle belongs to.
///
/// This is the webhook path: a rail says "refund `fake_ref_7` settled" and nothing else, and the
/// only way back to *whose* refund that is runs through here.
///
/// # An ambiguous handle is an error, never a choice
///
/// `(rail, rail_ref)` is expected to identify one movement, and for a real rail it does — handles
/// are unique within a provider. Nothing in the database enforces it, though, and the consequence
/// of quietly picking one of two matches is not a wrong row: it is a **ledger command posted
/// against somebody else's money**. That is not hypothetical. The first run of the rail-dispatch
/// suite had two in-memory rails that had each minted `fake_ref_4`; the lookup took the first row
/// and a settlement was posted discharging a refund that was still outstanding, while the refund it
/// belonged to stayed pending. Both books were wrong and nothing failed.
///
/// So ambiguity fails loudly. A rail answer that cannot be attributed to exactly one movement must
/// reach a human rather than be resolved by row order.
///
/// # Errors
/// [`DbError::Sql`] if the query fails, or if the handle matches more than one movement.
pub async fn by_rail_ref(
    conn: &mut PgConnection,
    rail: &str,
    rail_ref: &str,
) -> DbResult<Option<RailCallRow>> {
    let rows = sqlx::query(concat!(
        "SELECT ",
        columns!(),
        " FROM ever_now_rail_call WHERE rail = $1 AND rail_ref = $2 LIMIT 2"
    ))
    .bind(rail)
    .bind(rail_ref)
    .fetch_all(&mut *conn)
    .await
    .map_err(DbError::sql)?;

    if rows.len() > 1 {
        return Err(DbError::Sql(format!(
            "rail handle `{rail_ref}` on rail `{rail}` matches more than one movement — refusing \
             to guess which one a rail answer belongs to, because guessing posts money against the \
             wrong obligation"
        )));
    }
    rows.first().map(parse).transpose()
}

/// Records how a rail call ended.
///
/// `state` is one of the `STATE_*` constants. `rail_ref` is the rail's handle where there is one —
/// a release answers with `()` and a failure answers with nothing at all, so `None` here means
/// "there was no handle to record", never "forget the one you have": the update coalesces.
///
/// # Errors
/// [`DbError::Sql`] if the update fails.
pub async fn finish(
    conn: &mut PgConnection,
    movement_key: &str,
    state: &str,
    rail_ref: Option<&str>,
    last_error: Option<&str>,
) -> DbResult<()> {
    sqlx::query(
        "UPDATE ever_now_rail_call
            SET state = $2, rail_ref = COALESCE($3, rail_ref), last_error = $4, updated_at = now()
          WHERE movement_key = $1",
    )
    .bind(movement_key)
    .bind(state)
    .bind(rail_ref)
    .bind(last_error)
    .execute(&mut *conn)
    .await
    .map_err(DbError::sql)?;
    Ok(())
}

/// Records the rail's SUCCESS of a call that is still open — `in_flight` or `waiting` — and reports
/// whether it did. `false` means the row had already left those states: another worker that took
/// the job over finished it (or a person reconciled it), and the caller must roll back everything
/// its transaction did, or one rail answer is recorded — and its events published — twice
/// (spec 033).
///
/// # Errors
/// [`DbError::Sql`] if the update fails.
pub async fn finish_open(
    conn: &mut PgConnection,
    movement_key: &str,
    state: &str,
    rail_ref: Option<&str>,
) -> DbResult<bool> {
    let moved = sqlx::query(
        "UPDATE ever_now_rail_call
            SET state = $2, rail_ref = COALESCE($3, rail_ref), last_error = NULL, updated_at = now()
          WHERE movement_key = $1 AND state IN ('in_flight', 'waiting')
          RETURNING movement_key",
    )
    .bind(movement_key)
    .bind(state)
    .bind(rail_ref)
    .fetch_optional(&mut *conn)
    .await
    .map_err(DbError::sql)?;
    Ok(moved.is_some())
}

/// Atomically claims one terminal resolution for a rail movement.
///
/// The claim and the matching ledger entry must share a transaction. If ledger posting fails, the
/// transaction rolls back and the same fact remains deliverable; once it commits, an identical
/// delivery is a replay and a contradictory delivery is a conflict.
///
/// # Errors
/// [`DbError::Sql`] if the movement does not exist or storage rejects the claim.
pub async fn claim_resolution(
    conn: &mut PgConnection,
    movement_key: &str,
    resolution_kind: &str,
) -> DbResult<ResolutionClaim> {
    let won = sqlx::query_scalar::<_, String>(
        "UPDATE ever_now_rail_call
            SET resolution_kind = $2, resolved_at = now(), updated_at = now()
          WHERE movement_key = $1 AND resolution_kind IS NULL
      RETURNING resolution_kind",
    )
    .bind(movement_key)
    .bind(resolution_kind)
    .fetch_optional(&mut *conn)
    .await
    .map_err(DbError::sql)?;
    if won.is_some() {
        return Ok(ResolutionClaim::Won);
    }

    let existing = sqlx::query_scalar::<_, Option<String>>(
        "SELECT resolution_kind FROM ever_now_rail_call WHERE movement_key = $1",
    )
    .bind(movement_key)
    .fetch_optional(&mut *conn)
    .await
    .map_err(DbError::sql)?
    .flatten()
    .ok_or_else(|| {
        DbError::Sql(format!(
            "rail movement `{movement_key}` disappeared while claiming terminal resolution"
        ))
    })?;

    if existing == resolution_kind {
        Ok(ResolutionClaim::Replay)
    } else {
        Ok(ResolutionClaim::Conflict { existing })
    }
}

#[cfg(test)]
mod tests {
    use ever_now_core::{Currency, Money, MoneyPosition, ReturnKind};

    use super::{
        STATE_DECLINED, STATE_FAILED_PERMANENT, STATE_IN_FLIGHT, STATE_PARKED, STATE_SUCCEEDED,
        STATE_WAITING, position_of,
    };

    /// Every state this build writes, and what it means for a reader's money.
    ///
    /// A table rather than five asserts, because the thing that goes wrong here is an arm being
    /// *moved* between groups rather than being deleted, and a table shows the groups.
    const STATES: [(&str, MoneyPosition); 6] = [
        (STATE_SUCCEEDED, MoneyPosition::Accepted),
        (STATE_DECLINED, MoneyPosition::Failed),
        (STATE_FAILED_PERMANENT, MoneyPosition::Failed),
        (STATE_PARKED, MoneyPosition::Failed),
        (STATE_IN_FLIGHT, MoneyPosition::InFlight),
        (STATE_WAITING, MoneyPosition::InFlight),
    ];

    fn charged() -> Money {
        Money::from_minor(10_500, Currency::Usd)
    }

    /// The map, over every state this build can write.
    #[test]
    fn every_state_maps_to_the_position_a_reader_would_be_told() {
        for (state, expected) in STATES {
            assert_eq!(
                position_of(state, None),
                expected,
                "state `{state}` must read as {expected:?}"
            );
        }
    }

    /// 🛑 **The assertion this module exists for.** A terminal FAILURE must never read as an
    /// acceptance, because `MoneyPosition::Accepted` is one of only two positions whose sentence
    /// claims the money is moving — "a refund of $105.00 is on its way back to the card you paid
    /// with" — and saying that about a declined refund is the exact defect
    /// `crates/core/src/money_position.rs` exists to prevent.
    ///
    /// Stated as a property of the rendered sentence rather than of the enum, so it holds through
    /// a rename: no terminal-failure state may produce copy that claims a movement.
    #[test]
    fn no_terminal_failure_state_renders_as_money_on_its_way() {
        for state in [STATE_DECLINED, STATE_FAILED_PERMANENT, STATE_PARKED] {
            let line = position_of(state, None).line(ReturnKind::Refund, charged());
            for claim in ["is on its way", "has reached"] {
                assert!(
                    !line.contains(claim),
                    "state `{state}` claims a movement: {line}"
                );
            }
            assert!(
                line.contains("could not be returned"),
                "and it says what actually happened: {line}"
            );
        }
    }

    /// **The control for the one above.** `!contains` would hold on a map that returned a position
    /// with no sentence at all, so the state that DOES carry an acceptance must produce exactly
    /// that claim — which is what makes the absences above a decision rather than a vacancy.
    #[test]
    fn the_succeeded_state_does_render_as_money_on_its_way() {
        let line = position_of(STATE_SUCCEEDED, None).line(ReturnKind::Refund, charged());
        assert!(line.contains("is on its way"), "{line}");
        assert_eq!(position_of(STATE_SUCCEEDED, None), MoneyPosition::Accepted);
    }

    /// A resolution outranks the state: the rail's terminal answer is the later fact.
    #[test]
    fn a_resolution_wins_over_the_state_it_arrived_after() {
        assert_eq!(
            position_of(STATE_SUCCEEDED, Some("refund_settled")),
            MoneyPosition::Settled
        );
        assert_eq!(
            position_of(STATE_SUCCEEDED, Some("refund_failed")),
            MoneyPosition::Failed,
            "a succeeded call the rail later reported failed is FAILED, not accepted"
        );
    }

    /// A resolution kind a later migration adds and this build has not learnt reads as in flight —
    /// never as an arrival, and never as the state underneath it.
    ///
    /// Unreachable through Postgres today: `ever_now_rail_call_resolution_kind` is a `CHECK` over the
    /// two kinds above. That is exactly why it is asserted here — a mutation turning this arm into
    /// `Settled` (which would mail "your refund has reached the card you paid with" for a movement
    /// nobody has interpreted) survived the whole workspace suite.
    #[test]
    fn an_unrecognised_resolution_never_claims_an_arrival() {
        let position = position_of(STATE_SUCCEEDED, Some("refund_reversed_by_bank"));
        assert_eq!(position, MoneyPosition::InFlight);
        let line = position.line(ReturnKind::Refund, charged());
        assert!(!line.contains("has reached"), "{line}");
        assert!(!line.contains("is on its way"), "{line}");
    }

    /// An unknown STATE is in flight too — the movement exists, so it is not an absence.
    #[test]
    fn an_unrecognised_state_is_in_flight_and_not_unknown() {
        assert_eq!(
            position_of("reticulating_splines", None),
            MoneyPosition::InFlight,
            "a state this build has not learnt still names a movement that exists"
        );
    }
}
