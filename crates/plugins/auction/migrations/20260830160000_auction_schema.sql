-- The auction plugin's own schema (D70: plugin-owned migrations, one ordered runner).
--
-- Everything auction-shaped lives here; the ledger keeps the money truth and these tables keep
-- the mechanism state. Nothing in another plugin may touch p_auction, and this plugin touches
-- nothing of theirs (D21.1).

CREATE SCHEMA IF NOT EXISTS p_auction;

-- One row per seller who lists time. The floor is the ratchet (D9): raised to the winning bid at
-- every close; lowered only by an explicit reset, which takes effect at the next boundary and
-- never below a bid already committed (spec 003 US3.4).
CREATE TABLE IF NOT EXISTS p_auction.listing (
    seller            TEXT        PRIMARY KEY,
    -- The slot length on offer, in nanoseconds (matches ever_now_core::SlotDuration).
    block_nanos       BIGINT      NOT NULL CHECK (block_nanos > 0),
    floor_minor       BIGINT      NOT NULL CHECK (floor_minor >= 0),
    currency          TEXT        NOT NULL,
    -- An explicit reset waiting for the next auction boundary (D9). NULL = none pending.
    pending_floor_minor BIGINT,
    paused            BOOLEAN     NOT NULL DEFAULT FALSE,
    -- Seller's "start after" offset, capped at one block duration (D36) — enforced here too,
    -- because the cap is what makes the displayed datetime a bounded promise.
    lead_offset_nanos BIGINT      NOT NULL DEFAULT 0
                                  CHECK (lead_offset_nanos >= 0 AND lead_offset_nanos <= block_nanos),
    -- The tail of the seller's queue: when their last sold slot ends. Slots never start earlier.
    queue_until       TIMESTAMPTZ NOT NULL DEFAULT now(),
    created_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at        TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- One auction round. At most one open round per seller — the partial unique index is the
-- database stating D74 §2.11 (one rolling auction per seller) rather than trusting the code.
CREATE TABLE IF NOT EXISTS p_auction.round (
    id               TEXT        PRIMARY KEY,
    seller           TEXT        NOT NULL REFERENCES p_auction.listing(seller),
    block_nanos      BIGINT      NOT NULL,
    floor_minor      BIGINT      NOT NULL,
    currency         TEXT        NOT NULL,
    status           TEXT        NOT NULL CHECK (status IN ('open', 'settled', 'lapsed')),
    opened_at        TIMESTAMPTZ NOT NULL,
    scheduled_close  TIMESTAMPTZ NOT NULL,
    -- Disclosed on the auction page (US4.2): the close never moves past this.
    hard_cap         TIMESTAMPTZ NOT NULL,
    closed_at        TIMESTAMPTZ,
    leader_bidder    TEXT,
    leader_amount_minor BIGINT,
    leader_charged_minor BIGINT,
    leader_money_ref TEXT,
    leader_placed_at TIMESTAMPTZ
);

CREATE UNIQUE INDEX IF NOT EXISTS round_one_open_per_seller
    ON p_auction.round (seller) WHERE status = 'open';

-- Every bid, kept for the audit trail and the bidder's own history.
CREATE TABLE IF NOT EXISTS p_auction.bid (
    id          TEXT        PRIMARY KEY,
    round_id    TEXT        NOT NULL REFERENCES p_auction.round(id),
    bidder      TEXT        NOT NULL,
    amount_minor BIGINT     NOT NULL,
    currency    TEXT        NOT NULL,
    outcome     TEXT        NOT NULL CHECK (outcome IN ('leading', 'outbid', 'rejected', 'won')),
    placed_at   TIMESTAMPTZ NOT NULL
);

CREATE INDEX IF NOT EXISTS bid_round ON p_auction.bid (round_id);

-- The idempotency claim for bids (FR-4): a retried key returns the original outcome, verbatim,
-- and no second money movement exists. Same lesson as ledger_idempotency — balance cannot see a
-- duplicate, so the claim is written in the same transaction as the decision it records.
CREATE TABLE IF NOT EXISTS p_auction.bid_claim (
    idempotency_key TEXT        PRIMARY KEY,
    seller          TEXT        NOT NULL,
    response        JSONB       NOT NULL,
    claimed_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- A sold slot: the commitment the buyer saw, which is what they bought (D36). The displayed
-- datetime is authoritative; a later move is a notification event, never a silent correction.
CREATE TABLE IF NOT EXISTS p_auction.slot (
    id          TEXT        PRIMARY KEY,
    seller      TEXT        NOT NULL REFERENCES p_auction.listing(seller),
    round_id    TEXT,
    buyer       TEXT        NOT NULL,
    amount_minor BIGINT     NOT NULL,
    currency    TEXT        NOT NULL,
    start_at    TIMESTAMPTZ NOT NULL,
    end_at      TIMESTAMPTZ NOT NULL,
    status      TEXT        NOT NULL CHECK (status IN ('scheduled', 'running', 'done', 'moved')),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS slot_seller ON p_auction.slot (seller, end_at DESC);
