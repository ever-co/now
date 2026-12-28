-- The submission table stores every surface the screen knows about.
--
-- THE FAILURE THIS PREVENTS
--
-- `Surface` (crates/contracts/moderation) has `profile.tagline` and `profile.intake`, the profile
-- card's two fields. With a CHECK that lists only the original six, a seller who saves a card with
-- either field has it screened, the verdict comes back, and the INSERT that records the decision is
-- refused by the database:
--
--     new row for relation "submission" violates check constraint "submission_surface_check"
--
-- which the API returns as a 503 with a raw Postgres string in it. Not a validation refusal a
-- seller can act on — an outage, on the save button, for every seller who filled in the tagline.
--
-- WHAT KEEPS THE TWO LISTS TOGETHER
--
-- Every layer above the database can be right while this list is wrong: the two lists that have to
-- agree are an `IN (...)` inside a string literal in one language and a `match` arm in another. So
-- `crates/plugins/moderation-ai/src/lib.rs` carries a test that parses THIS FILE and compares the
-- constraint's list to `Surface::ALL`. A test comparing the enum to a copy of itself would pass
-- with the bug present.
--
-- WHY A NEW FILE RATHER THAN AN EDIT
--
-- `20260903140000_moderation_schema.sql` is applied, and an applied migration's statements never
-- change (`crates/db/migrations/README.md`).
--
-- The constraint is REPLACED rather than dropped: the new list is the old list plus the two
-- missing spellings, so every row that was legal stays legal and nothing that was refused before
-- and should still be refused becomes storable. An unknown surface is still not a surface.

ALTER TABLE p_moderation.submission
    DROP CONSTRAINT IF EXISTS submission_surface_check;

ALTER TABLE p_moderation.submission
    ADD CONSTRAINT submission_surface_check CHECK (surface IN (
        'profile.display_name', 'profile.bio', 'profile.tagline', 'profile.intake',
        'handle', 'tag.name', 'profile.link', 'feedback.text'));
