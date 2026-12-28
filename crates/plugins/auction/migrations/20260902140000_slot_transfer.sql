-- The seller's transfer (D77 Express, D92 timing): one Transfer per capture, never before the
-- refusal window closes, and never before the tier's guard has run past that (D91/D92).
--
-- `money.settled` only records that the seller is owed in the ledger; a transfer moves the money to
-- their position. These two columns are the slot's record of the transfer the
-- `payout.transfer` job made for it — the idempotency guard (a slot is transferred once) and the
-- fact a wallet can read.

ALTER TABLE p_auction.slot ADD COLUMN IF NOT EXISTS transfer_key TEXT;
ALTER TABLE p_auction.slot ADD COLUMN IF NOT EXISTS transferred_at TIMESTAMPTZ;
