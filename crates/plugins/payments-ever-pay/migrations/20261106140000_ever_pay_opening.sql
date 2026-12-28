-- SPDX-License-Identifier: Apache-2.0
-- What a sale's capture SENT to open its flow, written BEFORE the request goes out.
--
-- Ever Pay replays a `POST` for 24 hours on the same `Idempotency-Key` only if the body is the same
-- byte for byte; a retry that rebuilt the body (the clock decides whether `starts_at` is still
-- ahead, the seller's month decides the fee band) was answered `409 idempotency_key_reused`, and
-- after the replay window a retry would open a second flow. So the body is decided once, stored,
-- and every retry resends exactly it; a lost answer is recovered by the flow's own reference.
CREATE TABLE IF NOT EXISTS p_payments_ever_pay.opening (
    idempotency_key TEXT        PRIMARY KEY,
    slot_id         TEXT        NOT NULL,
    request         JSONB       NOT NULL,
    flow_id         TEXT,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- One flow per slot: a sale is one flow, however often its capture is retried or replayed.
CREATE UNIQUE INDEX IF NOT EXISTS movement_one_flow_per_slot
    ON p_payments_ever_pay.movement (slot_id) WHERE kind = 'flow';

-- A refund leg that returns money no capture took (the slot ran short, or never started) is
-- recorded too, so a flow's refunded total — across every refund movement — is one sum.
ALTER TABLE p_payments_ever_pay.refund ALTER COLUMN refund_id DROP NOT NULL;
CREATE INDEX IF NOT EXISTS refund_flow ON p_payments_ever_pay.refund (flow_id);
