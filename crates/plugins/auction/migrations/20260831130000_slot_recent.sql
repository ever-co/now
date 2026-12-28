-- The home page's activity feed reads sales by RECENCY across every seller: "the last time
-- somebody's hour sold". slot_seller leads with seller and cannot serve it, so without this the
-- feed sorts the whole slot table on every render of the busiest page in the product — the
-- unbounded read D24 forbids.
CREATE INDEX IF NOT EXISTS slot_recent ON p_auction.slot (created_at DESC);
