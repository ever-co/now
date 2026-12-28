-- `p_auction.slot.settled_at` — the moment this sale's money reached the seller.
--
-- # Why a new column rather than a new status
--
-- Every public track-record figure on Ever Now was gated on `status = 'done'`: the boards' TIME SOLD
-- column (`store::seller_stats`), the profile's track record (`store::seller_track`) and three of
-- the eight `/stats` tiles (`api::boards::stats`). That predicate is dead code in production.
-- `status` is written exactly once — the literal `'scheduled'` in `store::record_sale` — and
-- nothing ever advances it: the only `UPDATE`s against this table touch `contact_exchanged_at`,
-- `transfer_key`/`transferred_at` and `release_state`, the job kinds are `auction.close`,
-- `escrow.release` and `payout.transfer`, and there is no trigger on the table. The single writer
-- of `'done'` anywhere in the tree is the demo seeder.
--
-- So a real seller sold an hour for $95, the ledger credited them $85.50, and the board row read
-- **"Time sold —" beside "Earned $85.50"**: two columns of one row running on two clocks, one of
-- which had stopped. `/stats` said `slots_delivered 0`, `hours_delivered 0.0`, `time_gmv $0.00`
-- next to `buyers 1` — a buyer who had bought nothing. `Sort::HoursSold`, which D48 consequence 4
-- and D56 make a user-selectable ordering, put every real seller at zero.
--
-- The fix is to put both signals on the clock EARNED already uses. It cannot go the other way:
-- holding `earned` back to `'done'` would zero BOTH columns for ever, since nothing writes it.
--
-- `settled_at` is that clock, stated as a fact rather than inferred from a state machine that
-- does not run. It is stamped in the same transaction as the money:
--
--   * immediate lane (`money.release_at IS NULL`) — at `record_sale`, because a non-escrow sale
--     settles at close; that is the same instant `ever_now_ledger` credits `seller:{handle}`.
--   * escrow lane — in `store::set_release_state` when the gate moves to `'released'`, which is
--     the only path by which escrowed money becomes the seller's.
--
-- A `pending`, `disputed` or `refunded` slot has no `settled_at`, which is the honest answer: that
-- money is not the seller's yet, and may never be.
--
-- `status` and its CHECK are left exactly as they are (no-removal). When the
-- `scheduled → running → done` transition is eventually built, `status` becomes a statement about
-- DELIVERY and `settled_at` stays a statement about MONEY — two different facts that this schema
-- can then hold at once, rather than one column being asked to mean both.

ALTER TABLE p_auction.slot
    ADD COLUMN IF NOT EXISTS settled_at TIMESTAMPTZ;

-- Backfill, so the column describes history and not just the future. The rule is the same one the
-- writers use, read backwards off the stored gate:
--   * `none`     — never escrowed, so it settled when the row was created (close).
--   * `released` — escrow paid out; `resolved_at` when a dispute preceded it, else the scheduled
--                  release instant, else close.
-- Anything else (`pending`, `disputed`, `refunded`) stays NULL. `settled_at IS NULL` therefore
-- reads as "this money is not the seller's", never as "we did not record it".
UPDATE p_auction.slot
   SET settled_at = created_at
 WHERE settled_at IS NULL AND release_state = 'none';

UPDATE p_auction.slot
   SET settled_at = COALESCE(resolved_at, release_at, created_at)
 WHERE settled_at IS NULL AND release_state = 'released';

-- Partial, and keyed the way every reader reads it: per seller, settled only. `seller_stats`
-- answers up to ~50 sellers in one call on every board render, so this index is on the hot path.
CREATE INDEX IF NOT EXISTS slot_seller_settled
    ON p_auction.slot (seller, settled_at DESC) WHERE settled_at IS NOT NULL;

-- The `/stats` tiles scan the whole table rather than one seller; give them their own partial.
CREATE INDEX IF NOT EXISTS slot_settled
    ON p_auction.slot (settled_at) WHERE settled_at IS NOT NULL;
