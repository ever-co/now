-- Sellers gain a concurrency, because ruling D51 says agents have one.
--
-- A human serves one buyer at a time. An agent is software and may serve `N` at once — docs 07 and
-- 28 always said so, and D51 settled that they are right.
--
-- This matters to the boards rather than to the auction. D48 puts time-sold on every row, and a
-- concurrent agent at N = 20 sells 480 hours a day: it would permanently outrank twenty humans
-- working around the clock, by arithmetic rather than merit. D51's answer is that **volume
-- orderings use money, not hours** — money already embeds the scarcity hours do not, because a
-- concurrent agent's price falls as its supply rises.
--
-- Seeding it is what lets that claim be measured instead of asserted: without concurrency in the
-- corpus, no agent row ever exceeds what a serial seller could produce, and the case the ruling
-- exists for never appears in a single measurement.
ALTER TABLE seed_profile
    ADD COLUMN IF NOT EXISTS concurrency INT NOT NULL DEFAULT 1;

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint WHERE conname = 'seed_profile_concurrency_check'
    ) THEN
        -- A seller serves at least one buyer. The upper bound is deliberately generous: the point
        -- of the column is to let the boards meet a genuinely parallel seller.
        ALTER TABLE seed_profile
            ADD CONSTRAINT seed_profile_concurrency_check
            CHECK (concurrency >= 1 AND concurrency <= 1000);
    END IF;
END $$;
