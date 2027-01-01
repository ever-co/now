-- SPDX-License-Identifier: Apache-2.0
-- The checkout's fifth kind: `trial`, the fee of an approved trial application (spec 040 FR-011).
--
-- The fee was frozen by the approval, so the row carries the application it pays for, by value, and
-- the amount it was quoted at: `amount_minor` and `charged_minor` are the fee and `fee_minor` is 0,
-- so every reader of those columns reads a trial unchanged.

ALTER TABLE checkout_intent DROP CONSTRAINT IF EXISTS checkout_intent_kind_check;
ALTER TABLE checkout_intent ADD CONSTRAINT checkout_intent_kind_check
    CHECK (kind IN ('bid', 'claim', 'activation', 'purchase', 'trial'));

ALTER TABLE checkout_intent ADD COLUMN IF NOT EXISTS trial_application_id TEXT;

DO $$
BEGIN
    ALTER TABLE checkout_intent ADD CONSTRAINT checkout_intent_trial_application
        CHECK ((kind = 'trial') = (trial_application_id IS NOT NULL));
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;
