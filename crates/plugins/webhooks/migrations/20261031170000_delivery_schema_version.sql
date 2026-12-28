-- SPDX-License-Identifier: Apache-2.0
-- The version a delivery is posted at, decided once; and when each version was first written
-- (spec 033 FR-002).
--
-- `delivery.schema_version` is the version an endpoint pinned to an older shape is posted, decided
-- by the fan-out when it addresses the delivery and never again: every attempt posts it, so a
-- retry is the same bytes even if the endpoint's pins change or the overlap ends between attempts.
-- NULL means the body as written.
--
-- `version_first_seen` is the commit time of the earliest row of each event type and version the
-- fan-out has addressed: a version's release is its first row, whenever the deployment that writes
-- it goes out. A pin to an older version holds while the event was committed within 90 days of the
-- first row of any newer version — a date written into the code would shorten the window by every
-- day a deploy was delayed.

ALTER TABLE p_webhooks.delivery ADD COLUMN IF NOT EXISTS schema_version INT;
DO $$
BEGIN
    ALTER TABLE p_webhooks.delivery ADD CONSTRAINT webhook_delivery_schema_version_positive
        CHECK (schema_version IS NULL OR schema_version > 0);
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

CREATE TABLE IF NOT EXISTS p_webhooks.version_first_seen (
    event_type    TEXT        NOT NULL,
    version       INT         NOT NULL CHECK (version > 0),
    first_seen_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (event_type, version)
);
