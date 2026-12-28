-- What a displaced bid's money is called, and when a sale's contact exchange became due.
--
-- Two additions, both of which exist because a SURFACE has to tell the truth about money and
-- cannot derive it from what was stored before.
--
-- 1. `p_auction.bid` recorded the amount and the outcome, and nothing about the money. So the
--    dashboard could say "outbid" and could not say what happened to the money that bid had
--    committed — and the mail beside it said only that "nothing further is owed", because the
--    honest sentence needs a rail fact and nothing here could name one. `money_ref` is the hold
--    or capture the bid placed; `outbid_movement_key` is the `ever_now_rail_call` row for the
--    release or refund that displacing it booked, so the state of that money is one lookup away.
--    `charged_minor` is what the buyer actually paid (bid + buyer fee) — the number that is
--    released or refunded, which is never the bid.
--
-- 2. `p_auction.slot.contact_exchanged_at` marks the settlement window's contact exchange (D25,
--    ruled by D86). It is set once, by the settlement pass, and ONLY once the sale's capture has
--    succeeded at the rail — never at close, because a slot exists the moment an auction closes
--    and the buyer's money may still be in flight. Everything that discloses the buyer's address
--    to the seller reads this one column, so "before settlement" is a stored fact and not each
--    surface's own opinion.

ALTER TABLE p_auction.bid
    -- Bid + buyer fee: what was held or captured, and therefore what comes back.
    ADD COLUMN IF NOT EXISTS charged_minor       BIGINT,
    -- The hold/capture reference this bid placed (`Standing::money_ref`).
    ADD COLUMN IF NOT EXISTS money_ref           TEXT,
    -- `{entry_kind}|{plugin}:{reference}` — the `ever_now_rail_call` row for the release or refund
    -- that displacing this bid booked. NULL while the bid still leads, and NULL on a bid placed
    -- before this column existed, which reads as "not known" and never as "nothing happened".
    ADD COLUMN IF NOT EXISTS outbid_movement_key TEXT;

CREATE INDEX IF NOT EXISTS bid_bidder ON p_auction.bid (bidder, placed_at DESC);

ALTER TABLE p_auction.slot
    ADD COLUMN IF NOT EXISTS contact_exchanged_at TIMESTAMPTZ;

-- The settlement pass's claim query: slots whose contact exchange has not happened yet. Partial,
-- because every settled sale stays in this table for ever and only the unexchanged ones are work.
CREATE INDEX IF NOT EXISTS slot_contact_pending
    ON p_auction.slot (created_at) WHERE contact_exchanged_at IS NULL;
