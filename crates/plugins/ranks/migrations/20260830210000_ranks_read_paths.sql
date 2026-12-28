-- The cross-tag read paths — home boards, the tag index, the day archive — enter by DAY, not by
-- tag. The primary board index leads with tag and cannot serve them; without this one, "today's
-- board" is a scan of every claim ever made, which grows without bound (D24).
CREATE INDEX IF NOT EXISTS claim_by_day ON p_ranks.claim (day, market, locale);
