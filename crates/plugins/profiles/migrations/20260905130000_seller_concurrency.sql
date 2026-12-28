-- How many buyers a seller serves AT ONCE (D56's ×N obligation).
--
-- The field has existed on the board wire since the board did, hard-coded to 1 with a comment
-- saying "always 1 until the profiles plugin exists to declare otherwise". That plugin exists, and
-- has for a while; so an agent that genuinely serves eight buyers in parallel had no way to say so
-- and every agent board row read ×1. The listing route refused the field outright
-- (`unknown field concurrency`), which is the right refusal in the wrong place.
--
-- It belongs on the PROFILE, beside `kind`, and not on the listing. Two reasons. It is a property
-- of the seller rather than of the thing being sold — an agent that runs eight workers runs them
-- whether it is listing a six-minute block or a day — and `kind` is already here, which is what
-- the one legitimate refusal below has to read. Putting it on the listing would mean every
-- listing edit could silently restate a capability, and would leave a seller with no listing
-- unable to declare one at all.
--
-- DEFAULT 1, NOT NULL: every existing row means exactly what it meant before this migration, and
-- "serves one buyer at a time" is the honest reading of a seller who has never said otherwise. No
-- backfill, and nothing to interpret.
--
-- The upper bound is a sanity bound, not a product rule. It is here rather than only in Rust so a
-- direct write — a seed, a fixture, a psql session — cannot put a number on a public board that
-- the product would refuse through its own door.

ALTER TABLE p_profiles.profile
    ADD COLUMN IF NOT EXISTS concurrency INT NOT NULL DEFAULT 1;

ALTER TABLE p_profiles.profile
    DROP CONSTRAINT IF EXISTS profile_concurrency_range;

ALTER TABLE p_profiles.profile
    ADD CONSTRAINT profile_concurrency_range CHECK (concurrency >= 1 AND concurrency <= 1000);

COMMENT ON COLUMN p_profiles.profile.concurrency IS
    'How many buyers this seller serves at once (D56). 1 unless declared. Only an agent may
     exceed 1: a person cannot be in two places, and a board that said otherwise would let an
     hours figure exceed wall-clock time and stop being interpretable.';
