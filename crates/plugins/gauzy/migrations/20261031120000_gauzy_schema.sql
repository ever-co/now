-- SPDX-License-Identifier: Apache-2.0
-- The Gauzy connector (spec 041, ruling D125): one time feed per seller into the seller's own Gauzy.
--
-- Plugin-owned (D70). Workspaces, accounts and slots are referenced BY VALUE — no foreign key leaves
-- this schema — and every Gauzy id (tenant, organisation, project, employee, time log) is a UUID
-- Gauzy minted, carried as text.
--
-- # The four tables
--
-- `connection` is one seller's feed: a workspace's, or an account's when it has no workspace. The
-- connector user's refresh token is stored SEALED (XChaCha20-Poly1305 under `EVER_NOW_GAUZY_SECRET_KEY`,
-- the connection id as associated data) — `credential_key_id` names the key, never the key itself.
--
-- `employee_map` says which Gauzy employee a worker's time belongs to.
--
-- `record` is the idempotency map (FR-007): one row per time record, keyed by `record_key`, holding
-- the Gauzy time-log id once a create has answered. A create is only ever issued for a row with no
-- `gauzy_time_log_id`, under that row's lock, and the id is stored in the same transaction as the
-- state change — which is what makes a re-run, a restart mid-batch or a duplicate event create
-- nothing twice.
--
-- `seen` marks each consumed outbox row, the `p_notify.done` discipline. Not an outbox-id cursor:
-- outbox ids are ULIDs, minted in time order, and a transaction that minted an earlier id can commit
-- after one that minted a later id — a `> cursor` watermark would step over it for good.

CREATE SCHEMA IF NOT EXISTS p_gauzy;

CREATE TABLE IF NOT EXISTS p_gauzy.connection (
    id                    TEXT        NOT NULL,
    -- Exactly one owner: a seller workspace, or an account that has none.
    workspace_id          TEXT,
    account_id            TEXT,
    -- `https://…`, or loopback `http` (the fake Gauzy a test runs).
    api_url               TEXT        NOT NULL,
    tenant_id             TEXT        NOT NULL,
    organization_id       TEXT        NOT NULL,
    -- Where a record goes when its worker's mapping names no project.
    default_project_id    TEXT,
    credential_ciphertext BYTEA       NOT NULL,
    credential_nonce      BYTEA       NOT NULL,
    credential_key_id     TEXT        NOT NULL,
    status                TEXT        NOT NULL DEFAULT 'active',
    -- Why the connection is not `active`, in a sentence the console shows.
    status_reason         TEXT,
    -- When `needs_credentials` was last entered: the key the owner's mail dedupes on.
    status_since          TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_write_at         TIMESTAMPTZ,
    created_by            TEXT        NOT NULL,
    created_at            TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at            TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT gauzy_connection_pk PRIMARY KEY (id),
    CONSTRAINT gauzy_connection_one_owner CHECK ((workspace_id IS NULL) <> (account_id IS NULL)),
    CONSTRAINT gauzy_connection_status
        CHECK (status IN ('active', 'needs_credentials', 'disabled'))
);

-- One feed per owner. A reconnect updates the row in place, so its id — and with it the map and the
-- records — survive a disconnect.
CREATE UNIQUE INDEX IF NOT EXISTS gauzy_connection_workspace
    ON p_gauzy.connection (workspace_id) WHERE workspace_id IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS gauzy_connection_account
    ON p_gauzy.connection (account_id) WHERE account_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS p_gauzy.employee_map (
    connection_id TEXT        NOT NULL,
    -- `account`: a seller handle; `member`: a team member's handle (or position); `instance`: a
    -- usage report's `instance_ref`.
    worker_kind   TEXT        NOT NULL,
    worker_ref    TEXT        NOT NULL,
    employee_id   TEXT        NOT NULL,
    project_id    TEXT,
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT gauzy_employee_map_pk PRIMARY KEY (connection_id, worker_kind, worker_ref),
    CONSTRAINT gauzy_employee_map_connection
        FOREIGN KEY (connection_id) REFERENCES p_gauzy.connection (id),
    CONSTRAINT gauzy_employee_map_kind CHECK (worker_kind IN ('account', 'member', 'instance'))
);

CREATE TABLE IF NOT EXISTS p_gauzy.record (
    record_key          TEXT        NOT NULL,
    connection_id       TEXT        NOT NULL,
    source              TEXT        NOT NULL,
    seller_handle       TEXT        NOT NULL,
    slot_id             TEXT        NOT NULL,
    billing_day         DATE        NOT NULL,
    billing_tz          TEXT        NOT NULL,
    worker_kind         TEXT        NOT NULL,
    worker_ref          TEXT        NOT NULL,
    minutes             INTEGER     NOT NULL,
    version             INTEGER     NOT NULL,
    report_id           TEXT,
    reason              TEXT        NOT NULL,
    -- A slot record's real window (its piece of this day). NULL for a usage record, whose interval
    -- the layout chooses (FR-009).
    window_start        TIMESTAMPTZ,
    window_end          TIMESTAMPTZ,
    state               TEXT        NOT NULL DEFAULT 'pending',
    -- What Gauzy holds now: the id, and the interval, version, minutes and employee last written.
    gauzy_time_log_id   TEXT,
    started_at          TIMESTAMPTZ,
    stopped_at          TIMESTAMPTZ,
    written_version     INTEGER,
    written_minutes     INTEGER,
    written_employee_id TEXT,
    -- A slot record waits here until the buyer's refusal window has closed (a refusal or an upheld
    -- dispute refunds the slot in full, and a refunded slot has no record). NULL = not held.
    hold_until          TIMESTAMPTZ,
    attempts            INTEGER     NOT NULL DEFAULT 0,
    next_at             TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- The first failure of the current run of retries; a record retried for a day is parked.
    first_failed_at     TIMESTAMPTZ,
    -- Why the record is parked or `needs_mapping`, in Gauzy's words or ours.
    last_error          TEXT,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT gauzy_record_pk PRIMARY KEY (record_key),
    CONSTRAINT gauzy_record_connection
        FOREIGN KEY (connection_id) REFERENCES p_gauzy.connection (id),
    CONSTRAINT gauzy_record_source CHECK (source IN ('ever_now_slot', 'ever_now_usage')),
    CONSTRAINT gauzy_record_kind CHECK (worker_kind IN ('account', 'member', 'instance')),
    CONSTRAINT gauzy_record_state
        CHECK (state IN ('pending', 'written', 'needs_mapping', 'parked', 'corrected_to_zero')),
    CONSTRAINT gauzy_record_minutes CHECK (minutes BETWEEN 0 AND 1440),
    CONSTRAINT gauzy_record_version CHECK (version >= 1),
    CONSTRAINT gauzy_record_window
        CHECK ((window_start IS NULL) = (window_end IS NULL)
               AND (window_start IS NULL OR window_end > window_start)),
    CONSTRAINT gauzy_record_written
        CHECK (state <> 'written' OR gauzy_time_log_id IS NOT NULL)
);

-- The writer's query: what is due, per connection.
CREATE INDEX IF NOT EXISTS gauzy_record_due
    ON p_gauzy.record (connection_id, next_at)
    WHERE state = 'pending' AND hold_until IS NULL;
-- The hold pass's query: whose refusal window has closed.
CREATE INDEX IF NOT EXISTS gauzy_record_held
    ON p_gauzy.record (hold_until) WHERE hold_until IS NOT NULL;
-- A refund finds the records of its slot.
CREATE INDEX IF NOT EXISTS gauzy_record_slot ON p_gauzy.record (slot_id);
-- The layout reads one employee's day: what is already in Gauzy for them.
CREATE INDEX IF NOT EXISTS gauzy_record_employee_time
    ON p_gauzy.record (connection_id, written_employee_id, started_at)
    WHERE gauzy_time_log_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS p_gauzy.seen (
    outbox_id TEXT        NOT NULL,
    seen_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT gauzy_seen_pk PRIMARY KEY (outbox_id)
);

-- The feed starts from NOW. A connection is made after this migration runs, and every event already
-- in the outbox predates every connection, so marking them is what keeps the first pass from reading
-- the whole history to find nothing.
INSERT INTO p_gauzy.seen (outbox_id)
SELECT id FROM ever_now_outbox
 WHERE event_type IN ('time.slot_ended', 'usage.accepted', 'escrow.resolved', 'time.slot_cancelled')
ON CONFLICT DO NOTHING;
