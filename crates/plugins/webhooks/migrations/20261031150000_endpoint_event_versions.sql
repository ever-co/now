-- SPDX-License-Identifier: Apache-2.0
-- Per-endpoint version pins (spec 033 FR-002).
--
-- An endpoint may pin an event type to a published version of its shape: `{"time.slot_won": 2}`.
-- When that type moves to a new version, the pinned endpoint goes on being posted the version it
-- pinned for 90 days from the new version's publication, then the current one; an endpoint with no
-- pin for a type is posted what is written. The routes validate every pin against the catalogue
-- before storing it (a type it lists, a version it published), so the column holds only pins that
-- can be honoured; the CHECK keeps it an object so a reader never meets another shape.
--
-- Empty — every endpoint registered before this — means "the current version of everything",
-- which is what those endpoints have always been posted.

ALTER TABLE p_webhooks.endpoint
    ADD COLUMN IF NOT EXISTS event_versions JSONB NOT NULL DEFAULT '{}'::jsonb;
DO $$
BEGIN
    ALTER TABLE p_webhooks.endpoint ADD CONSTRAINT webhook_endpoint_event_versions_object
        CHECK (jsonb_typeof(event_versions) = 'object');
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;
