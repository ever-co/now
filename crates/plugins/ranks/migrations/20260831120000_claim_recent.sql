-- The activity feed enters by RECENCY — "the last ten things that happened on any board" — and
-- neither existing index can serve that: claim_board leads with tag, claim_by_day with day.
-- Without this one, the feed's ORDER BY updated_at DESC LIMIT 10 sorts every claim ever made,
-- on the most-requested page in the product. That is the unbounded read D24 forbids, and it
-- would get slower exactly as the feed got more interesting.
CREATE INDEX IF NOT EXISTS claim_recent ON p_ranks.claim (updated_at DESC);
