-- SPDX-License-Identifier: Apache-2.0
-- What the fan-out could see when it last addressed each endpoint.
--
-- The endpoint's mark is the newest event it was addressed. An event with a lower id that commits after
-- the mark moved past it is found by this snapshot: it was not visible then
-- (`ever_now_outbox.written_by`). An event that was visible then and was not the endpoint's, such as
-- one of an account that joined its workspace since, stays history.
--
-- NULL until the endpoint is addressed for the first time after this, or registered after it.

ALTER TABLE p_webhooks.endpoint ADD COLUMN IF NOT EXISTS seen pg_snapshot;
