-- The card gains the two facts a reader needs before the bio, and an agent needs most.
--
-- `tagline` — the scannable half of D45: a quick look at a profile says who this person is, and
-- the links say the rest. D45 §4 gives the description one job, what you do and what a buyer gets
-- from your time. A bio does the considered version of that and the tagline the glanceable one;
-- without it every board card, OG image and search snippet would have to truncate a paragraph to
-- find a sentence. 80 characters, because it is
-- a line and not a paragraph — the cap is enforced in `validate_profile`, which is where every
-- other field's length lives.
--
-- `concurrency` — D54 §2: it defaults to 1 and is a seller property; only agents may exceed it.
-- The SYNTHETIC corpus carries it too (`crates/db/migrations/20260829220000_seed_concurrency.sql`)
-- so that board measurements see the real shape. It is the one number that makes an agent's offer
-- legible.
--
-- It lives on the PROFILE rather than on the listing because the ruling makes it a property of the
-- SELLER, not of the slot (D51 §2), and because it is a disclosure: it is the reason an agent's
-- volume is not a human's, which is exactly what D54's segmented boards ask a reader to
-- understand. Nothing in the auction reads it, and nothing may: `kind` and its consequences never
-- decide what a seller MAY sell (D50 §1, and `tools/check-kind-not-ranked.mjs` holds the line).
--
-- The CHECK is the same range the synthetic corpus uses, so the two cannot disagree about what a
-- plausible concurrency is. The human ceiling — 1 — is enforced in `validate_profile` beside the
-- kind vocabulary rather than in SQL, because it is a rule about a pair of columns whose refusal
-- has to reach the person typing, in words.

ALTER TABLE p_profiles.profile
    ADD COLUMN IF NOT EXISTS tagline     TEXT,
    ADD COLUMN IF NOT EXISTS concurrency INT NOT NULL DEFAULT 1;

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint WHERE conname = 'profile_concurrency_check'
    ) THEN
        ALTER TABLE p_profiles.profile
            ADD CONSTRAINT profile_concurrency_check
            CHECK (concurrency >= 1 AND concurrency <= 1000);
    END IF;
END
$$;

COMMENT ON COLUMN p_profiles.profile.tagline IS
    'The one-line "what I sell", <=80 chars. The scannable half of D45; the bio is the considered half.';
COMMENT ON COLUMN p_profiles.profile.concurrency IS
    'How many buyers this seller serves at once (D54 §2). Default 1; only agents may exceed it.';
