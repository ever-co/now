-- A round keeps the terms its bidders were shown.
--
-- `round.block_nanos` has existed since the schema was written and `open_round` never read it: it
-- took the block, the escrow flag and the lead offset from the seller's CURRENT listing on every
-- read. So a seller could edit their listing while people were bidding and the close would honour
-- the new terms — the winner paying an hour's price for five minutes, or the escrow that was meant
-- to hold their money until they confirmed the time happened simply switched off. Neither is
-- visible to a bidder, who is bidding on a page that showed the old terms.
--
-- The floor was always snapshotted correctly. This adds the two columns that were missing so the
-- other three terms can be read from the round rather than from the listing.

ALTER TABLE p_auction.round
    ADD COLUMN IF NOT EXISTS escrow            BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN IF NOT EXISTS lead_offset_nanos BIGINT  NOT NULL DEFAULT 0;

-- Rounds that are open right now were opened under their seller's listing and have been read from
-- it ever since, so the listing IS their current effective terms. Backfilling from it is what keeps
-- an in-flight round behaving exactly as it did a moment before this migration ran; leaving the
-- column defaults would silently switch escrow off for every open escrowed round at deploy time,
-- which is the precise harm this migration exists to prevent.
UPDATE p_auction.round r
   SET escrow            = l.escrow,
       lead_offset_nanos = l.lead_offset_nanos
  FROM p_auction.listing l
 WHERE l.seller = r.seller
   AND r.status = 'open';

-- The defaults stay rather than being dropped, deliberately: during a rolling deploy an older
-- binary is still inserting rounds without naming these columns, and a NOT NULL without a default
-- would make every one of those inserts fail. The cost is that a round opened by an old binary
-- mid-deploy records escrow = false; the alternative is a hard outage on the write path.
COMMENT ON COLUMN p_auction.round.escrow IS
    'Frozen at open: whether this round''s sale is escrowed. Read from here, never from the listing — the listing governs the NEXT round.';
COMMENT ON COLUMN p_auction.round.lead_offset_nanos IS
    'Frozen at open: how far ahead of the queue this round''s slot sits. Read from here, never from the listing.';
COMMENT ON COLUMN p_auction.round.block_nanos IS
    'Frozen at open: how much time the winner receives. Written since the first schema; read only since the terms-freeze fix.';
