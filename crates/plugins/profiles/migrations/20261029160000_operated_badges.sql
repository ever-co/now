-- SPDX-License-Identifier: Apache-2.0
-- The Operated ("Ops") and Automated badges, and the agent track record (spec 031, D117).
--
-- Nine facts on the card. None of them is a badge: a badge is DERIVED at render time from these
-- (`badges::derive`), so a removed link takes Ops off every surface on the next read with no
-- second write to forget.
--
-- All nullable with no backfill, for the reason the access migration beside this one gives: a card
-- that never said it was operated has not said so, and inventing a value here would be inventing a
-- statement its owner never made. `badges_hidden` is the one exception, and it is `'{}'` rather
-- than NULL because "nothing switched off" is a real, complete answer the derivation reads.
--
-- Accepted for every kind (D50 §1): no CHECK below mentions `kind`. Which fields the dashboard
-- offers follows the kind; what the table will hold does not.

ALTER TABLE p_profiles.profile
    ADD COLUMN managed_by         TEXT,
    ADD COLUMN ever_ops_link      JSONB,
    ADD COLUMN automated          BOOLEAN,
    ADD COLUMN model_info         TEXT,
    ADD COLUMN autonomy           TEXT,
    ADD COLUMN skills             TEXT[],
    ADD COLUMN experience_summary TEXT,
    ADD COLUMN track_record       JSONB,
    ADD COLUMN badges_hidden      TEXT[] NOT NULL DEFAULT '{}';

-- Named, so a later widening drops them by name (the lesson `20261029140000_team_profiles.sql`
-- records about the kind CHECK Postgres named for us).
ALTER TABLE p_profiles.profile
    ADD CONSTRAINT profile_managed_by CHECK (managed_by = 'ever-ops'),
    -- The mark is a statement about a link, so there is no mark without one. The store
    -- clears `managed_by` in the same write that removes the link; this is what makes that
    -- the only way to remove it.
    ADD CONSTRAINT profile_managed_by_needs_link
        CHECK (managed_by IS NULL OR ever_ops_link IS NOT NULL),
    ADD CONSTRAINT profile_ever_ops_link_object
        CHECK (ever_ops_link IS NULL OR jsonb_typeof(ever_ops_link) = 'object'),
    ADD CONSTRAINT profile_autonomy CHECK (autonomy IN ('supervised', 'autonomous')),
    ADD CONSTRAINT profile_track_record_list
        CHECK (track_record IS NULL OR jsonb_typeof(track_record) = 'array'),
    -- Only Operated and Automated can be switched off. The kind badge is the per-row bot disclosure
    -- (D54 consequence 3) and has no switch.
    ADD CONSTRAINT profile_badges_hidden
        CHECK (badges_hidden <@ ARRAY['ops', 'automated']::TEXT[]);

COMMENT ON COLUMN p_profiles.profile.ever_ops_link IS
    'PRIVATE. {instance_url, kind, ref, provider_ref}: the Ever Ops instance and the agent, team or
     person there that operates this profile. Returned to the owner and nowhere else; the public
     reads select only whether it is present.';

COMMENT ON COLUMN p_profiles.profile.badges_hidden IS
    'PRIVATE. The badges the owner switched off, a subset of {ops, automated}. Read by the badge
     derivation as booleans; never rendered as a list.';

COMMENT ON COLUMN p_profiles.profile.track_record IS
    'A JSON array of at most 20 {project, role, operator, outcome, from, to} past engagements,
     screened as one text on profile.track_record. Only ever holds published bytes.';
