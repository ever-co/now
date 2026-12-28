-- SPDX-License-Identifier: Apache-2.0
-- One connected account receiving for many seller accounts (spec 034 FR-026–FR-033, ruling D120).
--
-- ## What does NOT change
--
-- `payee` keeps one KYC row per connected account (`UNIQUE (entity, connected_account)`), held by
-- the account that onboarded it. `account.updated` still lands on that one row, so its standing is
-- the standing of every account routed to it (FR-030) without a second copy to drift.
--
-- ## What is added
--
-- - `seller_of_record` — a payee staff registered (capability `payee.register`) as attachable by
--   any workspace under its entity: hosted Ever Ops paying for the providers it sells for.
-- - `payee_grant` — which workspaces may route payouts to which payee: the workspace's `own`
--   (onboarded by its owner) or an attached `seller_of_record`. Revoking is a column, never a
--   DELETE — who could be paid, and when, is history.
-- - `account_payout` — the per-account route. Transfers read it first and fall back to the
--   account's own payee row, so a personal seller is paid at the payee it onboarded (FR-029).
--
-- Tier, guard and refusal window stay per SELLING account (FR-031): nothing here is read by them.

CREATE TABLE IF NOT EXISTS p_payments_stripe.seller_of_record (
    entity             TEXT        NOT NULL,
    connected_account  TEXT        NOT NULL,                 -- acct_…
    -- What a workspace owner sees when choosing it, e.g. "Ever Ops (hosted) — Ever Co. LTD".
    label              TEXT        NOT NULL CHECK (char_length(btrim(label)) BETWEEN 1 AND 80),
    registered_by      TEXT        NOT NULL REFERENCES account (id),
    registered_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (entity, connected_account),
    FOREIGN KEY (entity, connected_account)
        REFERENCES p_payments_stripe.payee (entity, connected_account)
);

CREATE TABLE IF NOT EXISTS p_payments_stripe.payee_grant (
    entity             TEXT        NOT NULL,
    connected_account  TEXT        NOT NULL,
    workspace_id       TEXT        NOT NULL REFERENCES workspace (id),
    kind               TEXT        NOT NULL CHECK (kind IN ('own', 'seller_of_record')),
    granted_by         TEXT        NOT NULL REFERENCES account (id),
    granted_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    revoked_by         TEXT        REFERENCES account (id),
    revoked_at         TIMESTAMPTZ,
    FOREIGN KEY (entity, connected_account)
        REFERENCES p_payments_stripe.payee (entity, connected_account)
);

-- One LIVE grant of a payee per workspace; a revoked one stays beside a later re-grant.
CREATE UNIQUE INDEX IF NOT EXISTS payee_grant_live
    ON p_payments_stripe.payee_grant (entity, connected_account, workspace_id)
    WHERE revoked_at IS NULL;
CREATE INDEX IF NOT EXISTS payee_grant_workspace
    ON p_payments_stripe.payee_grant (workspace_id) WHERE revoked_at IS NULL;

CREATE TABLE IF NOT EXISTS p_payments_stripe.account_payout (
    entity             TEXT        NOT NULL,
    account_id         TEXT        NOT NULL REFERENCES account (id),
    connected_account  TEXT        NOT NULL,
    set_by             TEXT        NOT NULL,                 -- an account id, or a credential id
    set_at             TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (entity, account_id),
    FOREIGN KEY (entity, connected_account)
        REFERENCES p_payments_stripe.payee (entity, connected_account)
);

CREATE INDEX IF NOT EXISTS account_payout_payee
    ON p_payments_stripe.account_payout (entity, connected_account);
