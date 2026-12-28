-- The seeded corpus gains the seller's slot preset.
--
-- Why this matters more than it looks: ruling D44 makes slot size the seller's most consequential
-- setting — it decides their lead-time ceiling (D36), which market they appear in, how often they
-- transact, and how long one buyer can hold them. A 100 000-row corpus that models rates but
-- not slot sizes is missing the variable the product turns on, and every measurement taken against
-- it (D24) is measuring a simpler system than the one being built.
--
-- Under D50 the pair (rate, preset) is also what decides whether a seller is sellable at all: the
-- sale must clear the $10 minimum. The seeder therefore generates pairs that actually satisfy that
-- rule, so the corpus contains no listing the product itself would refuse.
--
-- Values match `ever_now_core::SlotPreset`'s serde representation exactly. Deliberately TEXT with a
-- CHECK rather than a Postgres enum: adding a preset should be a migration, not a type alteration
-- that locks the table.
ALTER TABLE seed_profile
    ADD COLUMN IF NOT EXISTS slot_preset TEXT NOT NULL DEFAULT 'hour';

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint WHERE conname = 'seed_profile_slot_preset_check'
    ) THEN
        ALTER TABLE seed_profile
            ADD CONSTRAINT seed_profile_slot_preset_check
            CHECK (slot_preset IN (
                'six_minutes', 'quarter_hour', 'half_hour', 'hour', 'day', 'week', 'month'
            ));
    END IF;
END $$;
