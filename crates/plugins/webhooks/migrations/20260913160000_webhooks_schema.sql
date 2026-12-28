-- Outbound webhooks (spec 020 US3): an operator's endpoint, and one delivery attempt ledger.
--
-- # Why deliveries are ROWS and not a queue
--
-- A webhook that failed is a fact the operator is entitled to see — "you sent me nothing" against
-- "we tried eight times and your host refused every one" is the whole of most integration support,
-- and a queue that drops the row on success or on give-up can answer neither. Every attempt lands
-- here, keyed by endpoint and outbox row, so the ledger IS the answer.
--
-- # The uniqueness that makes the fan-out idempotent
--
-- `(endpoint_id, outbox_id)` is unique. The pass claims work by INSERTing that pair, exactly as
-- `p_notify.done` does: whoever wins the insert owns the delivery, and a concurrent pass — three
-- replicas all running the worker — skips rather than sending the same event twice. An at-least-
-- once transport with an at-most-once claim is what "each subscriber sees each event once" means.

CREATE SCHEMA IF NOT EXISTS p_webhooks;

CREATE TABLE IF NOT EXISTS p_webhooks.endpoint (
    id           TEXT        PRIMARY KEY,
    -- Whose endpoint. Deliveries are the operator's own events; there is no cross-account fan-out.
    account_id   TEXT        NOT NULL,
    url          TEXT        NOT NULL,
    -- The signing secret, `whsec_` + base64. Returned to the operator ONCE at registration and
    -- never read back by any route — the only consumer is the signer in this crate.
    secret       TEXT        NOT NULL,
    -- The types this endpoint wants. EMPTY MEANS ALL, which is the only defensible default: an
    -- endpoint registered without a filter should not silently receive nothing, and an operator
    -- who wants everything should not have to enumerate a list that grows without them.
    event_types  TEXT[]      NOT NULL DEFAULT '{}',
    -- Set when the ladder gives up on this endpoint repeatedly. Disabled endpoints are SKIPPED,
    -- not deleted: the operator has to be able to see why their integration stopped.
    disabled_at  TIMESTAMPTZ,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS webhook_endpoint_account
    ON p_webhooks.endpoint (account_id)
    WHERE disabled_at IS NULL;

CREATE TABLE IF NOT EXISTS p_webhooks.delivery (
    id           TEXT        PRIMARY KEY,
    endpoint_id  TEXT        NOT NULL REFERENCES p_webhooks.endpoint(id),
    outbox_id    TEXT        NOT NULL,
    event_type   TEXT        NOT NULL,
    attempts     INTEGER     NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    -- When the next attempt is due. The ladder computes it; the sender reads it.
    next_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    delivered_at TIMESTAMPTZ,
    -- Set when the eighth attempt fails. A given-up delivery is never retried and never deleted.
    gave_up_at   TIMESTAMPTZ,
    -- The last HTTP status, or NULL where the request never got one (DNS, TLS, timeout).
    last_status  INTEGER,
    last_error   TEXT,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- The claim. One row per (endpoint, event), so a concurrent pass cannot send twice.
    UNIQUE (endpoint_id, outbox_id)
);

-- The sender's only query: what is due, oldest first.
CREATE INDEX IF NOT EXISTS webhook_delivery_due
    ON p_webhooks.delivery (next_at)
    WHERE delivered_at IS NULL AND gave_up_at IS NULL;

-- Where a new endpoint starts listening.
--
-- Stamped at registration with the newest outbox id that exists then, so a subscription means
-- "what happens from now on". Without it a fresh endpoint's watermark is the beginning of history:
-- it would be sent every event the product has ever emitted, and with a batch limit it would never
-- catch up — a backlog that grows faster than it drains, delivered to somebody who registered five
-- minutes ago expecting to hear about the next sale.
ALTER TABLE p_webhooks.endpoint
    ADD COLUMN IF NOT EXISTS since_outbox_id TEXT NOT NULL DEFAULT '';
