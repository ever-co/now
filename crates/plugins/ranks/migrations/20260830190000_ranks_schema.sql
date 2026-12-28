-- The rank lane's schema (spec 006, D34/D48/D54, plugin-owned per D70).

CREATE SCHEMA IF NOT EXISTS p_ranks;

-- One row per (seller, tag, locale, market, day): the day's summed claim. Additive top-ups
-- UPDATE the sum; the board is one row per seller by construction, never a GROUP BY.
CREATE TABLE IF NOT EXISTS p_ranks.claim (
    seller       TEXT        NOT NULL,
    tag          TEXT        NOT NULL,
    -- '' = the unscoped board. A locale-scoped claim ranks ONLY there (D19 Phase 3.1); the
    -- empty string rather than NULL because NULL breaks the primary key and "no locale" is a
    -- value, not an absence.
    locale       TEXT        NOT NULL DEFAULT '',
    -- 'human' | 'agent' — the board segment (D54). Never a validator input (D50).
    market       TEXT        NOT NULL CHECK (market IN ('human', 'agent')),
    -- The UTC day this claim bought (D74 §2.16: classification at landing, never a sweep).
    day          DATE        NOT NULL,
    amount_minor BIGINT      NOT NULL CHECK (amount_minor > 0),
    currency     TEXT        NOT NULL,
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (seller, tag, locale, market, day)
);

-- The board read: top claims for one (tag, locale, market, day), highest first.
CREATE INDEX IF NOT EXISTS claim_board
    ON p_ranks.claim (tag, locale, market, day, amount_minor DESC);

-- The idempotency claim for rank purchases (FR-4 discipline, same lesson as bids).
CREATE TABLE IF NOT EXISTS p_ranks.claim_key (
    idempotency_key TEXT        PRIMARY KEY,
    seller          TEXT        NOT NULL,
    response        JSONB       NOT NULL,
    claimed_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
