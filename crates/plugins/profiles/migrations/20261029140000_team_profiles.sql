-- SPDX-License-Identifier: Apache-2.0
-- Team profiles (spec 030, D116): `team` becomes the third seller kind, and a team carries
-- an ordered member list.
--
-- The kind CHECK was declared inline on the column, so Postgres named it `profile_kind_check`.
-- It is dropped BY THAT NAME rather than with `IF EXISTS`: a database whose constraint is named
-- anything else is a database this migration does not understand, and keeping a silent second
-- CHECK that still refuses `team` would surface as a 503 on the first team save instead of here.
-- The replacement carries an explicit name so the next widening does not depend on a default.
--
-- No stored row is invalidated: every value the old CHECK admitted, the new one admits.
ALTER TABLE p_profiles.profile DROP CONSTRAINT profile_kind_check;
ALTER TABLE p_profiles.profile
    ADD CONSTRAINT profile_kind CHECK (kind IN ('human', 'agent', 'team'));

-- One row per position in one team's list (FR-007). Written wholesale by
-- `store::replace_members`, exactly as `store::replace_links` writes links.
--
-- **No foreign key** to `account` or to `profile`, on either handle. The team's own handle is a
-- foreign identity referenced by value (D70), like every other table in this schema; a member's
-- handle is a statement the provider makes about who is on the team, and it need not be an Ever Now
-- seller at all (FR-010). Whether it links is decided at read time, never stored.
--
-- `published_at` is the screening gate (D85, FR-013): a held member is stored and absent from
-- every public read until an approval sets it.
CREATE TABLE p_profiles.team_member (
    team_handle   TEXT NOT NULL,
    position      SMALLINT NOT NULL,
    member_handle TEXT,
    display_name  TEXT NOT NULL CHECK (char_length(display_name) BETWEEN 1 AND 60),
    role          TEXT CHECK (role IS NULL OR char_length(role) BETWEEN 1 AND 60),
    member_kind   TEXT NOT NULL CHECK (member_kind IN ('human', 'agent')),
    -- FR-008: a fact about an agent only. Feature 031 renders it; this feature stores it.
    operated      BOOLEAN,
    is_lead       BOOLEAN NOT NULL DEFAULT false,
    published_at  TIMESTAMPTZ,
    PRIMARY KEY (team_handle, position),
    CONSTRAINT team_member_position CHECK (position >= 0),
    CONSTRAINT team_member_operated CHECK (member_kind = 'agent' OR operated IS NULL),
    -- US3: the person who answers for a team is a person.
    CONSTRAINT team_member_lead_is_human CHECK (NOT is_lead OR member_kind = 'human')
);

-- At most one lead per team. Partial, so the many non-lead rows cost nothing.
CREATE UNIQUE INDEX team_member_one_lead ON p_profiles.team_member (team_handle) WHERE is_lead;
