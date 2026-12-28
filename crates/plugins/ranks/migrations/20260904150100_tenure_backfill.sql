-- Backfills `p_ranks.tenure` from the claim rows that exist, so every seller already on a board
-- has a "ranked since" the moment this ships rather than only from their next claim onward.
--
-- WHAT THE OLD ROWS CAN AND CANNOT SAY
--
-- A claim row's `updated_at` is when that day's total LAST moved. For a seller's earliest day it
-- is therefore an upper bound on their first appearance — right to the minute for a seller who
-- claimed once that day, and up to one UTC day late for one who topped up before midnight. It is
-- the best moment the old schema recorded, and it is stated here as `ranked_since` because the
-- alternative — leaving pre-existing sellers with no tenure at all — would tell every board that
-- the sellers who were here first have no history, which is the opposite of the truth. Pre-launch
-- there is no real traffic, so the bound is a note rather than a defect; `last_claimed_at` is
-- `MAX(updated_at)` and exact either way.
--
-- A SEPARATE MIGRATION FROM THE TABLE, ON PURPOSE
--
-- The statement is idempotent (`ON CONFLICT DO NOTHING`: a tenure row that already exists is the
-- newer, better fact and is never overwritten by an aggregate of day rows), which makes these
-- exact bytes safe to run again. `crates/plugins/ranks/tests/claims.rs` does run them again,
-- against rows it writes in the shape an old pod would — so the backfill is proven by its own
-- bytes and not by a copy of them that could drift. That also gives an operator a way to close
-- the one gap a rolling deploy can open (a claim row written by an old pod after this ran):
-- `place_claim` heals it on that seller's next claim, and re-running this heals the rest.
INSERT INTO p_ranks.tenure (seller, tag, locale, market, ranked_since, last_claimed_at)
SELECT seller, tag, locale, market, MIN(updated_at), MAX(updated_at)
FROM p_ranks.claim
GROUP BY seller, tag, locale, market
ON CONFLICT (seller, tag, locale, market) DO NOTHING;
