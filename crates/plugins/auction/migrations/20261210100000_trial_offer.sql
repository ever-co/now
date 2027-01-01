-- SPDX-License-Identifier: Apache-2.0
-- The trial offer, and an operator window held for an approved application (spec 040; ruling D124).
--
-- A listing may offer a trial of one to four hours. `trial_offered` defaults to `false`, so every
-- listing written before this migration offers none and reads as it did; the hours are only ever
-- stored with the offer. Any kind of seller may offer one: nothing here reads `kind` (D50 §1).
ALTER TABLE p_auction.listing
    ADD COLUMN IF NOT EXISTS trial_offered BOOLEAN NOT NULL DEFAULT false,
    ADD COLUMN IF NOT EXISTS trial_hours SMALLINT;

DO $$
BEGIN
    ALTER TABLE p_auction.listing ADD CONSTRAINT listing_trial_hours
        CHECK (trial_hours BETWEEN 1 AND 4);
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

DO $$
BEGIN
    ALTER TABLE p_auction.listing ADD CONSTRAINT listing_trial_has_hours
        CHECK (NOT trial_offered OR trial_hours IS NOT NULL);
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

-- An approved application holds its start until it is paid or runs out. The CHECK was added inline by
-- `20261029130000_operator_slots`, so Postgres named it `operator_hold_holder_kind_check`; it is
-- dropped and added back under that same explicit name with the new value, a superset of the old
-- list, so every stored row still satisfies it.
ALTER TABLE p_auction.operator_hold DROP CONSTRAINT IF EXISTS operator_hold_holder_kind_check;
ALTER TABLE p_auction.operator_hold ADD CONSTRAINT operator_hold_holder_kind_check
    CHECK (holder_kind IN ('checkout', 'round', 'slot', 'trial'));
