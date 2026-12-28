-- D115's buyer fee depends on what the buyer has already won this calendar month (FR-003), read
-- at every checkout quote: `store::buyer_volume_since` sums `amount_minor` over the buyer's slots
-- created since the 1st. Without this index that read scans every slot ever sold.
CREATE INDEX IF NOT EXISTS slot_buyer_created ON p_auction.slot (buyer, created_at);
