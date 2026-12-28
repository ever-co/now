-- SPDX-License-Identifier: Apache-2.0
-- The workspace credential's ninth scope, `events.read` (spec 033).
--
-- The workspace's event replay (`GET /v1/seller-workspace/events`) carries, since the sale events'
-- version 2, each operated profile's Ever Ops link, the provider's id, team members and every sale's
-- price breakdown. It was readable with `payouts.read`, a scope minted to read sales and payouts;
-- reading the integration's whole event stream is a grant of its own. The closed vocabulary is a
-- column CHECK, so a new scope is a new CHECK: dropped by name and added back with `events.read`.
-- Every scope a credential already holds stays valid — the new list is a superset of the old.
ALTER TABLE workspace_credential DROP CONSTRAINT IF EXISTS workspace_credential_scopes_check;
ALTER TABLE workspace_credential ADD CONSTRAINT workspace_credential_scopes_check CHECK (
    cardinality(scopes) > 0
    AND scopes <@ ARRAY['accounts.write', 'listing.write', 'availability.write',
                        'webhooks.write', 'events.read', 'payouts.route', 'payouts.read',
                        'usage.write', 'trial.decide']::TEXT[]);
