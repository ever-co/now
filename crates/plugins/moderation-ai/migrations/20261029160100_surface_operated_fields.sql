-- SPDX-License-Identifier: Apache-2.0
-- The four screened fields of spec 031: an agent's model line, its skills, its experience
-- summary and its track record, each on a surface of its own so one held field never supersedes
-- another (FR-006).
--
-- The constraint is REPLACED with the old list plus the four new spellings, exactly as
-- `20261029140100_surface_team_member.sql` did, and for the reason that file records: a surface
-- the screen knows and the table refuses is a 503 on the save button.
-- `every_screened_surface_is_storable` reads the LAST migration that writes this constraint — this
-- one — and compares it to `Surface::ALL`.

ALTER TABLE p_moderation.submission
    DROP CONSTRAINT IF EXISTS submission_surface_check;

ALTER TABLE p_moderation.submission
    ADD CONSTRAINT submission_surface_check CHECK (surface IN (
        'profile.display_name', 'profile.bio', 'profile.tagline', 'profile.intake',
        'handle', 'tag.name', 'profile.link', 'feedback.text', 'profile.team_member',
        'profile.model_info', 'profile.skills', 'profile.experience_summary',
        'profile.track_record'));
