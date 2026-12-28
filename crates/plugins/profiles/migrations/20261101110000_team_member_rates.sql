-- SPDX-License-Identifier: Apache-2.0
-- A team member's own hourly rate (spec 037 FR-019).
--
-- What "Billed per member" lists as the team's price — the sum of its members' rates — is read
-- from these columns, and so is the refusal of that billing mode when a member has no rate: the
-- refusal is about missing rates, never about a member's kind (D50 §1).
--
-- A rate and its currency are one fact, so they are both present or both absent.

ALTER TABLE p_profiles.team_member
    ADD COLUMN IF NOT EXISTS rate_minor BIGINT,
    ADD COLUMN IF NOT EXISTS currency TEXT;

DO $$
BEGIN
    ALTER TABLE p_profiles.team_member ADD CONSTRAINT team_member_rate_positive
        CHECK (rate_minor > 0);
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

DO $$
BEGIN
    ALTER TABLE p_profiles.team_member ADD CONSTRAINT team_member_rate_has_a_currency
        CHECK ((rate_minor IS NULL) = (currency IS NULL));
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;
