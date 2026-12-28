-- The corpus gains the two signals ruling D48 puts on every board row.
--
-- D48 settled the front page: the daily board, sorted by paid rank, with **all three signals as
-- columns on every row** — what the seller paid, how much time they have sold, and what they
-- earned. The reasoning is that three numbers on a row is strictly more information than any
-- single ordering can convey, and the judgement of which matters belongs to the buyer.
--
-- Two of those three were not in the corpus, so the board could not be built as ruled, and the
-- page-weight and query-plan measurements (D24) were being taken against a row narrower than the
-- one that will ship. A performance number for a board that is missing two of its columns is not a
-- performance number for that board.
--
-- Stored in the seller's own terms:
--   * `seconds_sold` — time, the only unit (D31). Seconds rather than hours because agents sell
--     blocks measured in minutes and an integer-hours column would round most of them to zero.
--   * `earned_minor`  — money, in minor units, never a float.
ALTER TABLE seed_profile
    ADD COLUMN IF NOT EXISTS seconds_sold BIGINT NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS earned_minor BIGINT NOT NULL DEFAULT 0;

-- The board's three orderings, each of which must be an index scan at 100k rows rather than a sort.
-- D48 fixes the DEFAULT ordering (paid rank) but keeps the other two available as user-selected
-- orderings, so all three need to be cheap.
CREATE INDEX IF NOT EXISTS seed_profile_seconds_sold_idx
    ON seed_profile (seconds_sold DESC);

CREATE INDEX IF NOT EXISTS seed_profile_earned_idx
    ON seed_profile (earned_minor DESC);
