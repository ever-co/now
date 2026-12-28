-- SPDX-License-Identifier: Apache-2.0
-- Workspace webhook endpoints (spec 034 FR-034, ruling D120).
--
-- A seller workspace's Ever Ops instance registers ONE endpoint for the whole workspace
-- (`https://ops.example.com/v1/webhooks/now/{workspace_id}`) rather than one per account:
-- the workspace's accounts have no login of their own, and thirty endpoints that must be kept in step
-- are thirty chances to miss an event. So an endpoint is owned by EXACTLY ONE of an account or a
-- workspace — the CHECK says so — and the account endpoints that exist are untouched.
--
-- The fan-out addresses a workspace endpoint the topics every account of the workspace owns
-- (`account/…`, `money/…`, `seller/…`) plus `workspace/{id}`, computed in the statement so the
-- tenancy boundary is a WHERE clause, exactly as it is for an account endpoint.

ALTER TABLE p_webhooks.endpoint ADD COLUMN IF NOT EXISTS workspace_id TEXT;
ALTER TABLE p_webhooks.endpoint ALTER COLUMN account_id DROP NOT NULL;
DO $$
BEGIN
    ALTER TABLE p_webhooks.endpoint ADD CONSTRAINT webhook_endpoint_one_owner
        CHECK ((account_id IS NULL) <> (workspace_id IS NULL));
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

CREATE INDEX IF NOT EXISTS webhook_endpoint_workspace
    ON p_webhooks.endpoint (workspace_id, created_at DESC)
    WHERE workspace_id IS NOT NULL;

-- One LIVE endpoint per URL per workspace: an Ever Ops retry after a lost response must not register a
-- second endpoint (every event delivered twice, the first secret lost). The retry is told the URL is
-- registered and which endpoint it is; to rotate a lost secret, disable it and register again.
CREATE UNIQUE INDEX IF NOT EXISTS webhook_endpoint_workspace_url
    ON p_webhooks.endpoint (workspace_id, url)
    WHERE workspace_id IS NOT NULL AND disabled_at IS NULL;
