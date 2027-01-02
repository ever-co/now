-- SPDX-License-Identifier: Apache-2.0
-- A pool's unused hours can go back to the buyer (spec 039 FR-020, FR-022; ruling D123).
--
-- ## What came back is part of the pool
--
-- A sale's price ends in three places: paid to the seller for used hours, paid to the seller for
-- expired ones, or returned. The returned part is written beside the other two, so that at the close
-- the three add up to the price and no reader has to ask the ledger for it. The constant defaults
-- rewrite no row: until now nothing was ever returned from a pool in part.
--
-- ## The request is a moment, not an answer
--
-- A buyer asks, and the seller's reports have a little time to arrive before the hours are counted
-- (`money_back_asked_at`, `money_back_due_at`). Both stay after the decision: they are the record that
-- this buyer has used the one money-back their first purchase has.
ALTER TABLE p_auction.pool
    ADD COLUMN IF NOT EXISTS refunded_minutes     INT         NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS refunded_price_minor BIGINT      NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS refunded_fee_minor   BIGINT      NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS money_back_asked_at  TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS money_back_due_at    TIMESTAMPTZ;

DO $$
BEGIN
    ALTER TABLE p_auction.pool ADD CONSTRAINT pool_parts_within_the_sale
        CHECK (refunded_minutes >= 0 AND refunded_price_minor >= 0 AND refunded_fee_minor >= 0
               AND drawn_minutes + refunded_minutes <= minutes_total
               AND settled_price_minor + refunded_price_minor <= price_minor
               AND settled_fee_minor + refunded_fee_minor <= buyer_fee_minor);
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

DO $$
BEGIN
    ALTER TABLE p_auction.pool ADD CONSTRAINT pool_money_back_is_asked_then_due
        CHECK ((money_back_asked_at IS NULL) = (money_back_due_at IS NULL)
               AND (money_back_due_at IS NULL OR money_back_due_at >= money_back_asked_at));
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

-- One return of a pool's money, under the key its refund is booked with: why, how many minutes, and
-- what they were worth. Every refund fact the buyer and the seller are told is read from here.
CREATE TABLE IF NOT EXISTS p_auction.pool_refund (
    refund_key      TEXT        PRIMARY KEY,
    pool_id         TEXT        NOT NULL REFERENCES p_auction.pool (id),
    reason          TEXT        NOT NULL CHECK (reason IN ('cancellation', 'money_back',
                                                           'dispute_upheld')),
    minutes         INT         NOT NULL CHECK (minutes >= 0),
    price_minor     BIGINT      NOT NULL CHECK (price_minor >= 0),
    buyer_fee_minor BIGINT      NOT NULL CHECK (buyer_fee_minor >= 0),
    refunded_at     TIMESTAMPTZ NOT NULL
);

CREATE INDEX IF NOT EXISTS pool_refund_pool ON p_auction.pool_refund (pool_id, refunded_at);

-- Staff can return hours that were paid for and not yet sent to the seller, and no report says so.
ALTER TABLE p_auction.pool_reversal ALTER COLUMN version_id DROP NOT NULL;
