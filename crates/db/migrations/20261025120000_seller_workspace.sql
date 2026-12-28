-- SPDX-License-Identifier: Apache-2.0
-- Seller workspaces (spec 034, ruling D120): a provider's people, the seller accounts it owns, the
-- credential its Ever Ops instance acts under, and the audit of every write.
--
-- ## Why these are CORE tables
--
-- A workspace owns accounts, and the credential acts for them. Both are identity — the T2 core
-- that sessions, login tokens and operator keys already live in — so they sit beside `account`
-- rather than in a plugin schema a plugin could write to.
--
-- ## The one change to `account`
--
-- A person's account is a mailbox: `email NOT NULL UNIQUE`, and the magic link to that address is
-- the way in (D12). A workspace-owned seller account is not a person. It has one
-- handle, a profile, a listing and sales like any seller, and NO e-mail and NO login: the
-- workspace's people sign in as themselves and act for it (D120 §2). So `email` becomes nullable,
-- and a CHECK keeps the only NULL case the owned one. `UNIQUE` admits many NULLs, so the existing
-- constraint keeps meaning exactly what it meant for every address that exists.
--
-- `deactivated_at` is the reversible "stop selling and leave every public surface" switch of spec
-- 034 US9; retiring a handle stays the irreversible, console-only act it is (D88).

CREATE TABLE IF NOT EXISTS workspace (
    id                TEXT        PRIMARY KEY,                      -- ULID
    name              TEXT        NOT NULL CHECK (char_length(btrim(name)) BETWEEN 1 AND 80),
    owner_account_id  TEXT        NOT NULL REFERENCES account (id),
    -- The merchant of record the workspace contracts with (D66); a payee is attachable only under
    -- the entity it was onboarded with (FR-032).
    platform_entity   TEXT        NOT NULL,
    -- The seller terms the owner accepted for every account the workspace will hold (FR-002).
    tos_version       TEXT        NOT NULL,
    tos_accepted_at   TIMESTAMPTZ NOT NULL,
    created_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    suspended_at      TIMESTAMPTZ,
    suspended_reason  TEXT
);

CREATE INDEX IF NOT EXISTS workspace_owner ON workspace (owner_account_id);

-- People, never workspace-owned accounts: a member signs in with their own mailbox.
CREATE TABLE IF NOT EXISTS workspace_member (
    workspace_id  TEXT        NOT NULL REFERENCES workspace (id),
    account_id    TEXT        NOT NULL REFERENCES account (id),
    role          TEXT        NOT NULL CHECK (role IN ('owner', 'admin', 'member')),
    added_by      TEXT        NOT NULL REFERENCES account (id),
    added_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- An invited person is not yet a member: the role is live only once THEY accept, signed in
    -- with their own mailbox (FR-003). Until then they read nothing and receive no seller mail —
    -- an owner typing a wrong address must not route buyers' contact details to a stranger (D86).
    accepted_at   TIMESTAMPTZ,
    -- A person leaving is a column, never a DELETE: who could act for the workspace, and when,
    -- is history the audit log points back at.
    removed_at    TIMESTAMPTZ,
    PRIMARY KEY (workspace_id, account_id),
    CONSTRAINT workspace_member_owner_stays CHECK (role <> 'owner' OR removed_at IS NULL)
);

-- Exactly one owner row per workspace; "never ownerless" is the transfer's job (US edge cases).
CREATE UNIQUE INDEX IF NOT EXISTS workspace_member_one_owner
    ON workspace_member (workspace_id) WHERE role = 'owner';
CREATE INDEX IF NOT EXISTS workspace_member_account ON workspace_member (account_id);

ALTER TABLE account ADD COLUMN IF NOT EXISTS workspace_id   TEXT REFERENCES workspace (id);
ALTER TABLE account ADD COLUMN IF NOT EXISTS deactivated_at TIMESTAMPTZ;
ALTER TABLE account ALTER COLUMN email DROP NOT NULL;
-- Exactly one of the two: a person has a mailbox and no owning workspace; a workspace-owned seller
-- account has an owning workspace and no mailbox. Neither "both" nor "neither" is an account.
-- Guarded so a re-run of this file (a restored database) does not fail on an existing constraint.
DO $$
BEGIN
    ALTER TABLE account ADD CONSTRAINT account_email_xor_workspace
        CHECK ((email IS NULL) = (workspace_id IS NOT NULL));
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;
CREATE INDEX IF NOT EXISTS account_workspace ON account (workspace_id) WHERE workspace_id IS NOT NULL;

-- The credential a provider's Ever Ops instance uses (`ever_now_ws_…`).
--
-- It is NOT an `api_key` row: an operator key acts as one account on the buy side, capped (D96 §2);
-- a workspace credential acts for a workspace on the SELL side only and has no buy-side authority at
-- all, which is why it carries no caps (D120 §3). Two tables, so a lookup in one can never resolve a
-- credential of the other kind.
--
-- The scope vocabulary is closed here and in `ever_now_auth::workspace::Scope`, the same discipline
-- `account_scope` uses: an unknown scope can be neither named in code nor stored.
CREATE TABLE IF NOT EXISTS workspace_credential (
    id            TEXT        PRIMARY KEY,                          -- ULID
    workspace_id  TEXT        NOT NULL REFERENCES workspace (id),
    name          TEXT        NOT NULL CHECK (char_length(btrim(name)) BETWEEN 1 AND 60),
    -- SHA-256 of the raw token; the raw value leaves the process once (D12's discipline).
    token_hash    TEXT        NOT NULL UNIQUE,
    prefix        TEXT        NOT NULL,
    scopes        TEXT[]      NOT NULL CHECK (
                      cardinality(scopes) > 0
                      AND scopes <@ ARRAY['accounts.write', 'listing.write', 'availability.write',
                                          'webhooks.write', 'payouts.route', 'payouts.read',
                                          'usage.write', 'trial.decide']::TEXT[]),
    created_by    TEXT        NOT NULL REFERENCES account (id),
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_used_at  TIMESTAMPTZ,
    revoked_at    TIMESTAMPTZ
);

CREATE INDEX IF NOT EXISTS workspace_credential_live
    ON workspace_credential (workspace_id, created_at DESC) WHERE revoked_at IS NULL;

-- What `POST /v1/seller-workspace/accounts` was asked, so a replay answers the same account and a
-- reused idempotency key with a different handle is told so (FR-019).
CREATE TABLE IF NOT EXISTS workspace_account_request (
    workspace_id     TEXT        NOT NULL REFERENCES workspace (id),
    handle           TEXT        NOT NULL,
    idempotency_key  TEXT        NOT NULL CHECK (char_length(idempotency_key) BETWEEN 1 AND 200),
    account_id       TEXT        NOT NULL REFERENCES account (id),
    -- The kind declared at creation: authoritative for the account's write-once card kind.
    kind             TEXT        NOT NULL CHECK (kind IN ('human', 'agent', 'team')),
    created_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id, handle),
    UNIQUE (workspace_id, idempotency_key)
);

-- Every workspace write, in the write's own transaction (FR-050). Append-only history; it is also
-- what the per-workspace rate limits count, so they hold across API replicas with no extra store.
-- `detail` never carries a secret (no token, no factor code).
CREATE TABLE IF NOT EXISTS workspace_audit (
    id            BIGINT      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    workspace_id  TEXT        NOT NULL REFERENCES workspace (id),
    actor_kind    TEXT        NOT NULL CHECK (actor_kind IN ('session', 'credential', 'staff')),
    actor_id      TEXT        NOT NULL,
    action        TEXT        NOT NULL,
    target        TEXT,
    detail        JSONB       NOT NULL DEFAULT '{}'::JSONB,
    at            TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS workspace_audit_recent ON workspace_audit (workspace_id, at DESC);
-- "Who wrote this listing last" and "did deactivation pause it" read one account's newest row of
-- one action.
CREATE INDEX IF NOT EXISTS workspace_audit_target
    ON workspace_audit (workspace_id, target, action, id DESC);
