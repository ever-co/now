-- Rail dispatch: the record that a booked money movement owes a call to a payment rail.
--
-- Until this migration the money path was state-machine complete and rail-incomplete. `apply()`
-- posted the ledger entry and returned; the worker knew two job kinds, neither of them money; and
-- nothing in the product ever constructed a `PaymentRail`. A buyer who refused a slot got a refund
-- that was booked, recorded on the slot and mailed about — and their card was credited nothing,
-- while `refunds:pending` grew by one full charge, for ever.
--
-- Three separate guarantees are needed and they are deliberately NOT three mechanisms:
--
--   1. a booked rail-bound movement is dispatched exactly once   -> ever_now_job.dedupe_key
--   2. a movement in flight at the rail is a queryable FACT      -> ever_now_rail_call (in_flight)
--   3. a poisoned dispatch stops, visibly, instead of spinning   -> ever_now_job.parked_at
--
-- One table and two columns, because a second bookkeeping mechanism is a second thing that can
-- disagree with the first.

ALTER TABLE ever_now_job ADD COLUMN IF NOT EXISTS dedupe_key TEXT;

-- Set when a job must never run again unattended: a permanent rail failure, a decline, or an
-- attempt cap reached. Parked is not completed — the work did NOT happen, and recording that it
-- did is the failure this whole design exists to prevent.
ALTER TABLE ever_now_job ADD COLUMN IF NOT EXISTS parked_at TIMESTAMPTZ;

-- The dispatch guarantee, held by the database rather than by the caller reading before writing.
-- Partial so every job enqueued the old way (NULL key) stays exempt: `enqueue_job` is untouched.
CREATE UNIQUE INDEX IF NOT EXISTS ever_now_job_dedupe
    ON ever_now_job (dedupe_key) WHERE dedupe_key IS NOT NULL;

-- The claim index is PARTIAL, and adding `parked_at` to the claim predicate without recreating it
-- would leave every poisoned job sitting in the hot index for ever — the index would keep offering
-- rows the query then discards, and the working set the partial index exists to bound would grow
-- monotonically with exactly the rows nobody will ever run again.
DROP INDEX IF EXISTS ever_now_job_claimable;
CREATE INDEX ever_now_job_claimable
    ON ever_now_job (run_at NULLS FIRST, id)
    WHERE claimed_at IS NULL AND completed_at IS NULL AND parked_at IS NULL;

-- One row per money movement that owes a rail call.
--
-- It is written BEFORE the network call and committed, so a worker that dies mid-call leaves a
-- movement that is visible rather than inferred: "in_flight and nobody has answered" is a question
-- an operator can ask, where "the job row is claimed" is not.
CREATE TABLE IF NOT EXISTS ever_now_rail_call (
    -- '{entry_kind}|{plugin}:{reference}'.
    --
    -- Qualified by plugin because an UNqualified money reference was a real defect this repository
    -- has already paid for: two plugins minted `{key}:capture` from their callers' keys and the
    -- ledger, deduping on `(kind, reference)`, answered the second purchase with the first's
    -- entries. Keyed on the bare reference, this table would reintroduce exactly that collision.
    --
    -- The `kind` half is not optional either: `money.hold` references `{idempotency_key}` while
    -- `money.hold_released` references `{hold_id}`, and only the kind separates them — the same
    -- composition `ledger_idempotency` uses one tier down.
    movement_key    TEXT PRIMARY KEY,
    -- The ledger entry this call discharges.
    entry_id        BIGINT      NOT NULL,
    -- The entry's ULID — the rail-facing idempotency key, and the reason it is safe to send.
    --
    -- NOT the caller's reference: the ledger rules that a reference is caller-chosen opaque data
    -- and that echoing one hands a caller's secret to a stranger and to every log sink behind
    -- them. A ULID is ours, opaque, and stable across replay — `post()` returns the ORIGINAL ULID
    -- when it recognises a reference, so every retry of one movement sends one identical key.
    entry_ulid      TEXT        NOT NULL,
    -- authorize | capture | release | refund | transfer | payout (`RailOp::as_str`).
    op              TEXT        NOT NULL,
    rail            TEXT        NOT NULL,
    -- The plugin that proposed the movement.
    --
    -- Stored rather than re-derived because `plugin-host::apply` qualifies every money reference
    -- with the plugin that asked, so an outcome posted under a different id would land in a
    -- different reference namespace from the movement it resolves and the two would never dedupe.
    plugin          TEXT        NOT NULL,
    -- The originating `MoneyCommand`, verbatim.
    --
    -- A webhook arrives carrying the rail's handle and NOTHING else. Resolving it into a ledger
    -- command needs the amount and the payer whose obligation is restored, and by then the job
    -- payload that carried them is gone. Either this row is self-sufficient or the asynchronous
    -- half of every refund is unresolvable — so it is self-sufficient.
    command         JSONB       NOT NULL,
    -- in_flight | succeeded | declined | failed_permanent.
    state           TEXT        NOT NULL,
    -- The rail's own handle, once it has answered. NULL while in flight, and that is the point.
    rail_ref        TEXT,
    -- What was actually sent, recorded so a retry can be proven identical after the fact.
    idempotency_key TEXT        NOT NULL,
    attempts        INT         NOT NULL DEFAULT 0,
    last_error      TEXT,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Resolving an asynchronous rail answer (a webhook, a reconciler) means going from the rail's
-- handle back to the movement it belongs to. Deliberately not UNIQUE: uniqueness here would turn a
-- duplicated or replayed rail answer into an insert failure on an audit path, which is the one
-- place that must never refuse to record what it was told.
CREATE INDEX IF NOT EXISTS ever_now_rail_call_by_ref
    ON ever_now_rail_call (rail, rail_ref) WHERE rail_ref IS NOT NULL;

-- The operator's question, and the only one that matters during an incident: what is stuck?
CREATE INDEX IF NOT EXISTS ever_now_rail_call_in_flight
    ON ever_now_rail_call (created_at) WHERE state = 'in_flight';
