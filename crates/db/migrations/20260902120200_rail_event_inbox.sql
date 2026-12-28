-- The persistent twin of the payment contract's `RailOutcomes`: facts a rail delivered by
-- notification, waiting for the worker to resolve them.
--
-- Why an inbox rather than "the API resolves refunds where it receives them": the worker is the
-- only process that moves money at a rail (its own module doc says so), and resolving a rail fact
-- into a ledger command needs the plugin table the worker keeps. The API writes the FACT here in
-- the transaction that records the delivery; a db-backed `RailOutcomes` presents the
-- unacknowledged rows to the worker's existing `resolve_event_batch` path, byte for byte the
-- same code the fake's in-memory facts go through.

CREATE TABLE IF NOT EXISTS ever_now_rail_event (
    id              BIGINT      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    rail            TEXT        NOT NULL,
    -- The rail's handle for the object the fact is about (a refund, a dispute, a payout).
    reference       TEXT        NOT NULL,
    -- `RailEventKind`, serde-encoded.
    kind            JSONB       NOT NULL,
    occurred_at     TIMESTAMPTZ NOT NULL,
    -- The rail's own payload for the audit trail: the contract's `RailEvent.raw`.
    raw             JSONB       NOT NULL,
    -- `{rail}:{delivery id}`: one row per delivery, so a redelivered notification cannot
    -- present one fact twice.
    source_event    TEXT        NOT NULL UNIQUE,
    received_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- Stamped only after the consumer's ledger transaction committed; a rejected or crashed
    -- resolution presents the fact again rather than losing the only proof of what the rail did.
    acknowledged_at TIMESTAMPTZ
);

CREATE INDEX IF NOT EXISTS ever_now_rail_event_pending
    ON ever_now_rail_event (id) WHERE acknowledged_at IS NULL;
