-- SPDX-License-Identifier: Apache-2.0
-- One Ever Pay payee receiving for many seller accounts: spec 034's payee routing (FR-026–FR-033,
-- ruling D120) on the direct pipe: a workspace seller's sale opens its Ever Pay flow on the payee
-- the workspace routed that seller to, so the charge is made on THAT payee's own connected account.
-- Ever holds no money either way; only whose account is charged changes.
--
-- The three tables are the Stripe rail's (`p_payments_stripe`, migration 20261029120000) in this
-- plugin's own schema (a plugin owns its schema, D70; a sibling's tables are never read). A payee
-- is a `party` row of role `payee`, so every foreign key names the role; the constant `role`
-- column exists only to make that key expressible.
--
-- ## What does NOT change
--
-- `party` keeps one row per (entity, role, account): the payee's standing stays on the one row of
-- the account that connected it, so it is the standing of every account routed to it (FR-030).
-- Tier, guard and refusal window stay per SELLING account (FR-031): nothing here is read by them.

CREATE TABLE IF NOT EXISTS p_payments_ever_pay.seller_of_record (
    entity        TEXT        NOT NULL,
    role          TEXT        NOT NULL DEFAULT 'payee' CHECK (role = 'payee'),
    party_id      TEXT        NOT NULL,                       -- pye_…
    -- What a workspace owner sees when choosing it.
    label         TEXT        NOT NULL CHECK (char_length(btrim(label)) BETWEEN 1 AND 80),
    registered_by TEXT        NOT NULL REFERENCES account (id),
    registered_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (entity, party_id),
    FOREIGN KEY (entity, role, party_id) REFERENCES p_payments_ever_pay.party (entity, role, party_id)
);

CREATE TABLE IF NOT EXISTS p_payments_ever_pay.payee_grant (
    entity       TEXT        NOT NULL,
    role         TEXT        NOT NULL DEFAULT 'payee' CHECK (role = 'payee'),
    party_id     TEXT        NOT NULL,
    workspace_id TEXT        NOT NULL REFERENCES workspace (id),
    kind         TEXT        NOT NULL CHECK (kind IN ('own', 'seller_of_record')),
    granted_by   TEXT        NOT NULL REFERENCES account (id),
    granted_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- Revoking is a column, never a DELETE: who could be paid, and when, is history.
    revoked_by   TEXT        REFERENCES account (id),
    revoked_at   TIMESTAMPTZ,
    FOREIGN KEY (entity, role, party_id) REFERENCES p_payments_ever_pay.party (entity, role, party_id)
);

-- One LIVE grant of a payee per workspace; a revoked one stays beside a later re-grant.
CREATE UNIQUE INDEX IF NOT EXISTS payee_grant_live
    ON p_payments_ever_pay.payee_grant (entity, party_id, workspace_id)
    WHERE revoked_at IS NULL;
CREATE INDEX IF NOT EXISTS payee_grant_workspace
    ON p_payments_ever_pay.payee_grant (workspace_id) WHERE revoked_at IS NULL;

-- The per-account route. A capture reads it first and falls back to the account's own payee, so a
-- personal seller is charged on the payee it connected (FR-029), exactly as before this table.
CREATE TABLE IF NOT EXISTS p_payments_ever_pay.account_payout (
    entity     TEXT        NOT NULL,
    account_id TEXT        NOT NULL REFERENCES account (id),
    role       TEXT        NOT NULL DEFAULT 'payee' CHECK (role = 'payee'),
    party_id   TEXT        NOT NULL,
    set_by     TEXT        NOT NULL,                          -- an account id, or a credential id
    set_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (entity, account_id),
    FOREIGN KEY (entity, role, party_id) REFERENCES p_payments_ever_pay.party (entity, role, party_id)
);

CREATE INDEX IF NOT EXISTS account_payout_payee
    ON p_payments_ever_pay.account_payout (entity, party_id);
