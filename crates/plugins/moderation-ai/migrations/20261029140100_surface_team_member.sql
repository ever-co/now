-- SPDX-License-Identifier: Apache-2.0
-- `profile.team_member` (spec 030): a team's members are screened one subject per member
-- (FR-013), on a surface of their own so a held member can never supersede a held bio.
--
-- The constraint is REPLACED with the old list plus the one new spelling, exactly as
-- `20260905160000_surface_tagline_intake.sql` did, and for the reason that file records: the enum
-- and this list are written in two languages, and a surface the screen knows and the table refuses
-- is a 503 on the save button. `every_screened_surface_is_storable` reads the LAST migration that
-- writes this constraint — this one — and compares it to `Surface::ALL`.

ALTER TABLE p_moderation.submission
    DROP CONSTRAINT IF EXISTS submission_surface_check;

ALTER TABLE p_moderation.submission
    ADD CONSTRAINT submission_surface_check CHECK (surface IN (
        'profile.display_name', 'profile.bio', 'profile.tagline', 'profile.intake',
        'handle', 'tag.name', 'profile.link', 'feedback.text', 'profile.team_member'));
