-- SPDX-License-Identifier: Apache-2.0
-- Sign-in through an OpenID Connect issuer (Ever ID), beside the magic link (spec 044).
--
-- Two tables, for two different lifetimes.
--
-- `oidc_login` is one sign-in ATTEMPT: minted when the browser is sent to the issuer, consumed once
-- when it comes back. Two bearer values belong to it and both are stored only as SHA-256s, like
-- every other one in this schema: the `state` (it travels in URLs, through the issuer and back) and
-- the `binding` (it never leaves the browser's own cookie). The consuming UPDATE needs both, so a
-- callback URL that leaks — a log, a screenshot, a history sync — redeems nothing without the
-- cookie of the browser that started the attempt. The PKCE verifier is stored as itself, because
-- the code exchange must send it; it is worthless without the issuer's one-time code, lives ten
-- minutes, and is spent by the same UPDATE. `provider` binds the attempt to one issuer, so a code
-- minted by one can never be redeemed through another's callback.
--
-- `account_identity` binds an issuer's subject to an account, per provider. The FIRST sign-in finds
-- or creates the account through the issuer's VERIFIED e-mail — the same proof a magic link gives —
-- and every later one follows the subject, so changing the address at the issuer does not move the
-- person to another account. One subject per account per provider: a second subject for an
-- account that already has one is refused rather than silently re-pointed.

CREATE TABLE IF NOT EXISTS oidc_login (
    state_hash    TEXT        PRIMARY KEY,
    binding_hash  TEXT        NOT NULL,
    provider      TEXT        NOT NULL CHECK (provider ~ '^[a-z][a-z0-9_]{1,31}$'),
    code_verifier TEXT        NOT NULL,
    expires_at    TIMESTAMPTZ NOT NULL,
    consumed_at   TIMESTAMPTZ,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);
-- The sweep of spent and expired attempts reads by expiry.
CREATE INDEX IF NOT EXISTS oidc_login_expires_at ON oidc_login (expires_at);

CREATE TABLE IF NOT EXISTS account_identity (
    provider        TEXT        NOT NULL CHECK (provider ~ '^[a-z][a-z0-9_]{1,31}$'),
    subject         TEXT        NOT NULL CHECK (length(subject) BETWEEN 1 AND 255),
    account_id      TEXT        NOT NULL REFERENCES account (id),
    -- The address that proved the link, as the issuer stated it then. History, not identity:
    -- the account's own `email` is the mailbox, and this column is never read to sign anyone in.
    email_at_link   TEXT,
    linked_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_sign_in_at TIMESTAMPTZ,
    PRIMARY KEY (provider, subject),
    CONSTRAINT account_identity_one_per_provider UNIQUE (provider, account_id)
);
