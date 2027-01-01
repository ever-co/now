-- SPDX-License-Identifier: Apache-2.0
-- How long an approved trial's hours can be used (spec 040 FR-014, FR-021; rulings D123, D124).
--
-- Written with the approval, as the fee is, so a later change of the listing or of the deployment's
-- terms never reaches somebody who was already approved. NULL is a trial of one block of time: every
-- application before this migration, and every one a listing sold by the block approves.
ALTER TABLE p_trials.application ADD COLUMN IF NOT EXISTS valid_days SMALLINT;

DO $$
BEGIN
    ALTER TABLE p_trials.application ADD CONSTRAINT application_valid_days
        CHECK (valid_days BETWEEN 1 AND 365);
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;
