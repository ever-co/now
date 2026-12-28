-- SPDX-License-Identifier: Apache-2.0
-- Two guards on retries.
--
-- `opening.attempt`: when a retry finds that no flow was ever opened for the sale (the first POST
-- never reached Ever Pay), the sale is priced AGAIN at that moment — a running slot over the time
-- now left — and the new body is stored before it is sent, under a key of its own
-- (`<key>#<attempt>`) so it can never collide with whatever the first attempt left at Ever Pay.
ALTER TABLE p_payments_ever_pay.opening ADD COLUMN IF NOT EXISTS attempt INT NOT NULL DEFAULT 0;

-- `refund_claim`: what each refund movement CLAIMS of a flow, taken under a row lock on the flow
-- before any money moves, so two refunds of one flow under different keys cannot both pass the
-- "never more than the sale charged" check and then both refund.
CREATE TABLE IF NOT EXISTS p_payments_ever_pay.refund_claim (
    idempotency_key TEXT        PRIMARY KEY,
    flow_id         TEXT        NOT NULL,
    amount_minor    BIGINT      NOT NULL CHECK (amount_minor > 0),
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS refund_claim_flow ON p_payments_ever_pay.refund_claim (flow_id);
