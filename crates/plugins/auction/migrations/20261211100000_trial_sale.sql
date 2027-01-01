-- SPDX-License-Identifier: Apache-2.0
-- A paid trial is a sold slot (spec 040 FR-014; ruling D124).
--
-- `trial_application_id` names the application it was sold for, by value: no key crosses into the
-- trials plugin's schema. It is NULL on every slot sold before this migration and on every other sale.
-- It is also what the money reads exclude a trial by: its fee is not a price of time, so it is in no
-- buyer's month, no floor and no published price (FR-013).
ALTER TABLE p_auction.slot ADD COLUMN IF NOT EXISTS trial_application_id TEXT;

-- One standing sale per application, whatever two payments do at once.
CREATE UNIQUE INDEX IF NOT EXISTS slot_one_per_trial
    ON p_auction.slot (trial_application_id)
    WHERE trial_application_id IS NOT NULL AND release_state NOT IN ('void', 'refunded');

-- The end of the seller's queue as an open round's bidders were shown it. Until a trial could be sold
-- beside an open round, no sale moved the queue under one, so the round read the listing's own. NULL
-- still means exactly that; a trial writes it, so the round's start stays what its bidders saw.
ALTER TABLE p_auction.round ADD COLUMN IF NOT EXISTS queue_until TIMESTAMPTZ;
