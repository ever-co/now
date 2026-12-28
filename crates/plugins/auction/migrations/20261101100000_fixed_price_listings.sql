-- SPDX-License-Identifier: Apache-2.0
-- Fixed-price listings, hour blocks, parallel lanes and team billing modes (spec 037;
-- ruling D122, which amends D9 for fixed-price listings).
--
-- ## Mode
--
-- A listing is sold either by AUCTION (today's market, byte for byte: the floor, the D9 ratchet, one
-- open round per seller) or at a FIXED PRICE: an hourly list price, the one-block offer at that
-- price, and up to five hour-block offers with a discount the seller chooses. A fixed-price sale
-- never writes the floor, the pending reset or the list price (D122) and opens no round.
--
-- `mode` defaults to `auction`, so every listing written before this migration reads exactly as it
-- did: adding a column with a constant default is a catalogue change in Postgres, and no row is
-- rewritten.
--
-- ## Lanes
--
-- A fixed-price listing sells on as many parallel queues as the seller's concurrency (spec 037
-- FR-016, FR-017). Lane 0 is the listing's own `queue_until`, so a listing that never sells in
-- parallel has no lane row at all; lanes 1…n-1 are written the first time a sale lands on them.
-- The auction plugin never reads the concurrency: the composition root hands it in.

ALTER TABLE p_auction.listing
    ADD COLUMN IF NOT EXISTS mode TEXT NOT NULL DEFAULT 'auction',
    ADD COLUMN IF NOT EXISTS list_price_minor BIGINT,
    ADD COLUMN IF NOT EXISTS billing_mode TEXT;

DO $$
BEGIN
    ALTER TABLE p_auction.listing ADD CONSTRAINT listing_mode
        CHECK (mode IN ('auction', 'fixed_price'));
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

DO $$
BEGIN
    ALTER TABLE p_auction.listing ADD CONSTRAINT listing_list_price_positive
        CHECK (list_price_minor > 0);
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

-- A fixed-price listing without a price is not a listing anybody can buy from.
DO $$
BEGIN
    ALTER TABLE p_auction.listing ADD CONSTRAINT listing_fixed_price_has_a_price
        CHECK (mode = 'auction' OR list_price_minor IS NOT NULL);
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

-- How a team's list price is meant (spec 037 FR-018). Never derived from `kind` (D50 §1).
DO $$
BEGIN
    ALTER TABLE p_auction.listing ADD CONSTRAINT listing_billing_mode
        CHECK (billing_mode IN ('per_member', 'team_rate'));
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

-- The hour-block offers of a fixed-price listing (FR-006), written wholesale: a save replaces the
-- stored list in one transaction. The one-block offer at list price is implied and never stored.
CREATE TABLE IF NOT EXISTS p_auction.block_offer (
    seller       TEXT     NOT NULL REFERENCES p_auction.listing (seller),
    hours        INT      NOT NULL CHECK (hours BETWEEN 1 AND 1000),
    discount_bps INT      NOT NULL DEFAULT 0 CHECK (discount_bps BETWEEN 0 AND 9000),
    -- At most five offers per listing: the positions say so.
    position     SMALLINT NOT NULL CHECK (position BETWEEN 0 AND 4),
    PRIMARY KEY (seller, hours)
);

CREATE UNIQUE INDEX IF NOT EXISTS block_offer_position ON p_auction.block_offer (seller, position);

-- Lanes 1…n-1 of a fixed-price listing (lane 0 is `listing.queue_until`).
CREATE TABLE IF NOT EXISTS p_auction.listing_lane (
    seller      TEXT        NOT NULL REFERENCES p_auction.listing (seller),
    lane        SMALLINT    NOT NULL CHECK (lane >= 0),
    queue_until TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (seller, lane)
);

-- Which lane a fixed-price sale was scheduled on. NULL for every auction sale, before and after.
ALTER TABLE p_auction.slot
    ADD COLUMN IF NOT EXISTS lane SMALLINT;

DO $$
BEGIN
    ALTER TABLE p_auction.slot ADD CONSTRAINT slot_lane_non_negative
        CHECK (lane IS NULL OR lane >= 0);
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

CREATE INDEX IF NOT EXISTS slot_seller_lane
    ON p_auction.slot (seller, lane, start_at) WHERE lane IS NOT NULL;
