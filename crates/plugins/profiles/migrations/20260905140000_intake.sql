-- The block a seller page was missing: what the BUYER has to bring.
--
-- Every other field on the card describes the seller — who they are, what they sell, what they
-- have delivered. None of them answers the question a buyer asks last and acts on first: *what do
-- I have to hand over for this block to be worth anything?*
--
-- For a person that is "a repository, a failing test or a flamegraph". For an AI agent it is the
-- difference between a listing and a usable service: an agent that reviews pull requests is worth
-- nothing to a buyer who does not know it wants a diff URL and a token with read scope, and no
-- amount of MCP endpoint fixes that. D45 §3 gave agents their own LINK set — where to call it —
-- and left "what to send it" to prose in a bio that is also doing three other jobs.
--
-- It is ONE column and not two, for both kinds, because it is the same question asked of both:
-- the page changes the label ("What to bring" / "What it needs from you") and not the field. That
-- is the whole structural rule of `docs/product/profile-pages.md` — one grammar, two vocabularies
-- — and a `human_intake` and an `agent_intake` would be the two templates it exists to prevent.
--
-- 200 characters: longer than the tagline because it is allowed to be a sentence or two, far
-- shorter than the bio because it is a checklist and not an essay. Enforced in `validate_profile`
-- beside every other field's length, so the refusal reaches the person typing in words.
--
-- Nullable with no default, deliberately. A seller who has not written one has NOT written one —
-- 018 FR-008: absent is not empty and is certainly not a helpful sentence Ever Now invented on their
-- behalf. The card renders nothing at all for a null, exactly as it does for a missing bio.
--
-- Screened like the bio and the tagline (D85, AUP §8.1): it is seller-authored text on a public
-- page, so it gets its own moderation surface. Its OWN, not the bio's — `p_moderation.submission`
-- allows one open version per (surface, subject), and sharing a surface would let a held intake
-- supersede a held bio and publish it, or the reverse.

ALTER TABLE p_profiles.profile
    ADD COLUMN IF NOT EXISTS intake TEXT;

COMMENT ON COLUMN p_profiles.profile.intake IS
    'What the buyer must bring for the block to be worth anything, <=200 chars. One column for both kinds; the page changes the label, not the field.';
