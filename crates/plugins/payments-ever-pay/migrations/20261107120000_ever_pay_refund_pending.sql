-- SPDX-License-Identifier: Apache-2.0
-- A refund leg sent to Ever Pay whose outcome is not known yet.
--
-- Written BEFORE the leg is sent and removed when its answer is known — recorded as a refund when it
-- moved money, deleted when Ever Pay refused it for good. While a row exists:
--   - the refund's retry sends EXACTLY this leg again (same charge, amount and `Idempotency-Key`),
--     never a re-planned one: re-planning newest-first after the flow captured again would pick a
--     different charge, which is a second refund under a new key;
--   - every other refund of the flow waits, because planning now would count the pending money as
--     still refundable.
CREATE TABLE IF NOT EXISTS p_payments_ever_pay.refund_pending (
    idempotency_key TEXT        NOT NULL,
    charge_id       TEXT        NOT NULL,
    flow_id         TEXT        NOT NULL,
    amount_minor    BIGINT      NOT NULL CHECK (amount_minor > 0),
    provider_key    TEXT        NOT NULL,
    sent_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (idempotency_key, charge_id)
);

CREATE INDEX IF NOT EXISTS refund_pending_flow ON p_payments_ever_pay.refund_pending (flow_id);
