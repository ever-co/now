-- SPDX-License-Identifier: Apache-2.0
-- Minute pools: hours paid out to the seller as they are used (spec 039; ruling D123, which amends
-- D89 for these listings alone).
--
-- ## Settlement
--
-- A listing settles each sale as a BLOCK (today's rule, byte for byte) or as a POOL. Both new
-- columns have constant defaults, so every listing written before this migration reads as it did and
-- no row is rewritten.
--
-- ## A pool is a sale, drawn down
--
-- The sale's own row stays `slot`: who bought, from whom, the capture. Its `pool` row, written in the
-- same transaction, holds what is drawn from it. Every writer of a pool locks the SLOT row first, so
-- the slot's lock is the pool's.
ALTER TABLE p_auction.listing
    ADD COLUMN IF NOT EXISTS settlement TEXT NOT NULL DEFAULT 'block',
    ADD COLUMN IF NOT EXISTS pool_validity_days INT NOT NULL DEFAULT 90;

DO $$
BEGIN
    ALTER TABLE p_auction.listing ADD CONSTRAINT listing_settlement
        CHECK (settlement IN ('block', 'pool'));
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

DO $$
BEGIN
    ALTER TABLE p_auction.listing ADD CONSTRAINT listing_pool_validity
        CHECK (pool_validity_days BETWEEN 30 AND 365);
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

-- A pool pays only for reported work already, so it is never held behind the escrow gate as well.
DO $$
BEGIN
    ALTER TABLE p_auction.listing ADD CONSTRAINT listing_pool_is_not_escrow
        CHECK (settlement = 'block' OR NOT escrow);
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

CREATE TABLE IF NOT EXISTS p_auction.pool (
    id                  TEXT        PRIMARY KEY,
    slot_id             TEXT        NOT NULL UNIQUE REFERENCES p_auction.slot (id),
    -- The workspace whose reports draw it, by value: no key crosses into identity's schema.
    workspace_id        TEXT        NOT NULL,
    currency            TEXT        NOT NULL,
    price_minor         BIGINT      NOT NULL CHECK (price_minor >= 0),
    buyer_fee_minor     BIGINT      NOT NULL CHECK (buyer_fee_minor >= 0),
    -- What the minutes count. NULL until the first report says, on a listing with no billing mode.
    unit                TEXT        CHECK (unit IN ('instance_minutes', 'team_minutes',
                                                    'member_minutes', 'human_minutes')),
    minutes_total       INT         NOT NULL CHECK (minutes_total > 0),
    drawn_minutes       INT         NOT NULL DEFAULT 0,
    -- What the parts so far paid of the price and of the buyer fee. At the close, or the expiry, they
    -- are the two amounts themselves.
    settled_price_minor BIGINT      NOT NULL DEFAULT 0,
    settled_fee_minor   BIGINT      NOT NULL DEFAULT 0,
    starts_at           TIMESTAMPTZ NOT NULL,
    expires_at          TIMESTAMPTZ NOT NULL,
    -- The buyer's first pool from this workspace, counted at the sale.
    first_purchase      BOOLEAN     NOT NULL,
    expiry_rule         TEXT        NOT NULL DEFAULT 'settle_to_seller'
                                    CHECK (expiry_rule IN ('settle_to_seller')),
    status              TEXT        NOT NULL DEFAULT 'active'
                                    CHECK (status IN ('active', 'frozen', 'refunded', 'expired',
                                                      'closed')),
    last_report_at      TIMESTAMPTZ,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    closed_at           TIMESTAMPTZ,
    CONSTRAINT pool_draws_within_its_minutes
        CHECK (drawn_minutes BETWEEN 0 AND minutes_total),
    CONSTRAINT pool_settles_within_its_price
        CHECK (settled_price_minor BETWEEN 0 AND price_minor
               AND settled_fee_minor BETWEEN 0 AND buyer_fee_minor),
    CONSTRAINT pool_outlives_its_start CHECK (expires_at > starts_at)
);

-- "The buyer's earlier pools from this workspace", and the pools a report may draw.
CREATE INDEX IF NOT EXISTS pool_workspace ON p_auction.pool (workspace_id, expires_at);

-- One version of one engagement's minutes on one billing day.
CREATE TABLE IF NOT EXISTS p_auction.usage_report (
    id               TEXT        PRIMARY KEY,
    -- The day's own id, the same in every version of it: what the workspace, its payouts and the
    -- events name.
    report_id        TEXT        NOT NULL,
    workspace_id     TEXT        NOT NULL,
    engagement_ref   TEXT        NOT NULL,
    profile_handle   TEXT        NOT NULL,
    billing_day      DATE        NOT NULL,
    billing_tz       TEXT        NOT NULL,
    -- `superseded`: a provisional version another one of its day came after. It counts nowhere and is
    -- kept for its key, so that it is answered the same when it is sent again.
    status           TEXT        NOT NULL CHECK (status IN ('provisional', 'superseded', 'final')),
    version          INT         NOT NULL CHECK (version > 0),
    previous_minutes INT         NOT NULL CHECK (previous_minutes >= 0),
    minutes          INT         NOT NULL CHECK (minutes >= 0),
    unit             TEXT        NOT NULL CHECK (unit IN ('instance_minutes', 'team_minutes',
                                                          'member_minutes', 'human_minutes')),
    by_instance      JSONB       NOT NULL DEFAULT '[]',
    by_member        JSONB       NOT NULL DEFAULT '[]',
    trial_minutes    INT         NOT NULL DEFAULT 0 CHECK (trial_minutes >= 0),
    overage_minutes  INT         NOT NULL DEFAULT 0 CHECK (overage_minutes >= 0),
    work_summary     TEXT,
    idempotency_key  TEXT        NOT NULL,
    fingerprint      TEXT        NOT NULL,
    acknowledgement  JSONB       NOT NULL,
    accepted_at      TIMESTAMPTZ NOT NULL,
    UNIQUE (workspace_id, idempotency_key)
);

CREATE UNIQUE INDEX IF NOT EXISTS usage_report_one_final_version
    ON p_auction.usage_report (workspace_id, engagement_ref, profile_handle, billing_day, version)
    WHERE status = 'final';

CREATE INDEX IF NOT EXISTS usage_report_day
    ON p_auction.usage_report (workspace_id, engagement_ref, profile_handle, billing_day);

-- What a version draws from each pool, whole: the next version's change is against these.
CREATE TABLE IF NOT EXISTS p_auction.pool_draw (
    version_id TEXT NOT NULL REFERENCES p_auction.usage_report (id),
    pool_id    TEXT NOT NULL REFERENCES p_auction.pool (id),
    minutes    INT  NOT NULL CHECK (minutes > 0),
    PRIMARY KEY (version_id, pool_id)
);

-- One part of a sale's price that became the seller's: an accepted version's minutes, or, with no
-- report, what was left when the pool expired.
CREATE TABLE IF NOT EXISTS p_auction.pool_slice (
    id                   TEXT        PRIMARY KEY,
    pool_id              TEXT        NOT NULL REFERENCES p_auction.pool (id),
    version_id           TEXT        REFERENCES p_auction.usage_report (id),
    minutes              INT         NOT NULL CHECK (minutes >= 0),
    price_minor          BIGINT      NOT NULL CHECK (price_minor >= 0),
    buyer_fee_minor      BIGINT      NOT NULL CHECK (buyer_fee_minor >= 0),
    -- What corrections took back of it, in all.
    reversed_minutes     INT         NOT NULL DEFAULT 0,
    reversed_price_minor BIGINT      NOT NULL DEFAULT 0,
    reversed_fee_minor   BIGINT      NOT NULL DEFAULT 0,
    settled_at           TIMESTAMPTZ NOT NULL,
    transfer_key         TEXT        UNIQUE,
    transferred_at       TIMESTAMPTZ,
    CONSTRAINT slice_gives_back_what_it_took
        CHECK (reversed_minutes BETWEEN 0 AND minutes
               AND reversed_price_minor BETWEEN 0 AND price_minor
               AND reversed_fee_minor BETWEEN 0 AND buyer_fee_minor)
);

CREATE INDEX IF NOT EXISTS pool_slice_pool ON p_auction.pool_slice (pool_id, settled_at);
CREATE INDEX IF NOT EXISTS pool_slice_settled ON p_auction.pool_slice (settled_at);

-- One step of a correction down: how much of one slice came back, and when.
CREATE TABLE IF NOT EXISTS p_auction.pool_reversal (
    id              TEXT        PRIMARY KEY,
    slice_id        TEXT        NOT NULL REFERENCES p_auction.pool_slice (id),
    version_id      TEXT        NOT NULL REFERENCES p_auction.usage_report (id),
    minutes         INT         NOT NULL CHECK (minutes >= 0),
    price_minor     BIGINT      NOT NULL CHECK (price_minor >= 0),
    buyer_fee_minor BIGINT      NOT NULL CHECK (buyer_fee_minor >= 0),
    -- The slice had already been sent to the seller, so what came back is taken from later transfers.
    after_transfer  BOOLEAN     NOT NULL,
    netted_minor    BIGINT      NOT NULL DEFAULT 0 CHECK (netted_minor >= 0),
    netted_whole    BOOLEAN     NOT NULL DEFAULT false,
    reversed_at     TIMESTAMPTZ NOT NULL
);

CREATE INDEX IF NOT EXISTS pool_reversal_slice ON p_auction.pool_reversal (slice_id);
CREATE INDEX IF NOT EXISTS pool_reversal_owed
    ON p_auction.pool_reversal (reversed_at) WHERE after_transfer AND NOT netted_whole;

-- How much of a reversal one transfer carried: the `adjustment` lines of `payout.paid`.
CREATE TABLE IF NOT EXISTS p_auction.pool_netting (
    slice_id     TEXT   NOT NULL REFERENCES p_auction.pool_slice (id),
    reversal_id  TEXT   NOT NULL REFERENCES p_auction.pool_reversal (id),
    amount_minor BIGINT NOT NULL CHECK (amount_minor > 0),
    PRIMARY KEY (slice_id, reversal_id)
);
