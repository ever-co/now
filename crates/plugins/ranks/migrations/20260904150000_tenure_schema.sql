-- WHEN a seller was ranked on a board: the moment they FIRST
-- appeared on it, and the moment of their LATEST claim onto it.
--
-- THE FACT THE SCHEMA COULD NOT STATE
--
-- `p_ranks.claim` is one row per (seller, board, DAY), and its only clock is `updated_at`, which
-- moves on every top-up. So "when did @maria first take rank on `design`" was not a query anybody
-- could write: the first day's row is gone from today's board, and even on that day the row
-- records when its total last MOVED, not when it opened.
--
-- This table is that fact, stated once per (seller, board) rather than per day, so that a board
-- row and a profile can both read it with one primary-key lookup regardless of how many days the
-- seller has been buying. Deriving it at read time from the claim rows instead would scan every
-- day the seller ever claimed, on the busiest page in the product, and grow without bound (D24).
--
-- `ranked_since` is the seller's FIRST appearance on this board, on any day. It does not assert
-- an unbroken run: a seller who claimed on the 1st and again on the 4th has been "ranked since"
-- the 1st. That is the intended reading — WHEN they were ranked — and the label on
-- every surface says exactly that and no more; a continuous-tenure ("every day since") figure is
-- a different fact, and if it is ever wanted it is a third column, not a redefinition of this one.
--
-- `last_claimed_at` is the moment of the latest claim onto this board — the same instant today's
-- claim row carries in `updated_at`, kept here so that a board the seller is NOT on today can
-- still say when they last were.
--
-- Both are written by `place_claim` in the same transaction as the claim row and the money, so
-- neither can disagree with the board it describes. Nothing deletes from this table.
CREATE TABLE IF NOT EXISTS p_ranks.tenure (
    seller          TEXT        NOT NULL,
    tag             TEXT        NOT NULL,
    -- '' = the unscoped board, for the same reason `p_ranks.claim.locale` is: a locale-scoped
    -- board is a different board, not a roll-up (D19 Phase 3.1), and it gets its own tenure.
    locale          TEXT        NOT NULL DEFAULT '',
    -- 'human' | 'agent' (D54) — the board segment. Never a validator input (D50).
    market          TEXT        NOT NULL CHECK (market IN ('human', 'agent')),
    ranked_since    TIMESTAMPTZ NOT NULL,
    last_claimed_at TIMESTAMPTZ NOT NULL,
    -- A first appearance after the latest claim is not a state this table can be in. Held as a
    -- constraint rather than trusted to the writer, because the writer runs on several pods with
    -- several clocks (see `place_claim`'s LEAST/GREATEST).
    CHECK (ranked_since <= last_claimed_at),
    -- The key leads with `seller`: a board row looks one seller up by the full key, and a profile
    -- lists every board one seller holds by the prefix. One index serves both.
    PRIMARY KEY (seller, tag, locale, market)
);

COMMENT ON TABLE p_ranks.tenure IS
    'When a seller was ranked on a board: first appearance and latest claim, per (seller, tag, '
    'locale, market). Written in the claim''s own transaction; read by board rows and profiles.';
COMMENT ON COLUMN p_ranks.tenure.ranked_since IS
    'The moment this seller FIRST appeared on this board, on any day. First appearance, not an '
    'unbroken run — "ranked since" on every surface means exactly this.';
COMMENT ON COLUMN p_ranks.tenure.last_claimed_at IS
    'The moment of this seller''s latest claim onto this board; equals today''s claim row''s '
    'updated_at while they hold a position, and outlives it once they do not.';
