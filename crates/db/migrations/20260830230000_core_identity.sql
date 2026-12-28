-- Identity: accounts, magic-link login tokens, sessions, and the mail outbox (D12).
--
-- Auth is T2 core — the un-overridable part of the stack — so its tables live in the CORE set,
-- not a plugin schema. Bearer tokens are high-entropy, HASHED at rest, TTL'd and single-purpose,
-- and sessions are rows here, so every replica sees the same set.
--
-- Every secret column stores a SHA-256 of the token, never the token: these are 256-bit random
-- values, so an offline attacker gains nothing brute-forceable from a dump, and the raw value
-- exists only in the one HTTP response (or email) that carried it.

CREATE TABLE IF NOT EXISTS account (
    id          TEXT        PRIMARY KEY,          -- ULID
    email       TEXT        NOT NULL UNIQUE,
    -- The root-namespace handle (now.ever.co/{handle}), claimed at first listing. NULL until then:
    -- a buyer needs no handle, and minting one implicitly would squat the namespace.
    handle      TEXT        UNIQUE,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- One outstanding magic link per issue; consumed exactly once. Expired and consumed rows are
-- kept — they are the login audit trail, and the volume is trivial.
CREATE TABLE IF NOT EXISTS login_token (
    token_hash  TEXT        PRIMARY KEY,
    email       TEXT        NOT NULL,
    expires_at  TIMESTAMPTZ NOT NULL,
    consumed_at TIMESTAMPTZ,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS session (
    token_hash  TEXT        PRIMARY KEY,
    account_id  TEXT        NOT NULL REFERENCES account (id),
    expires_at  TIMESTAMPTZ NOT NULL,
    revoked_at  TIMESTAMPTZ,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS session_account ON session (account_id);

-- Outbound mail as data, drained by whatever sender the deployment configures (the notifier
-- contract's job, later). Writing mail into the login transaction means a magic link cannot be
-- issued-but-unrecorded; a dev environment reads this table instead of running SMTP.
CREATE TABLE IF NOT EXISTS mail_outbox (
    id          BIGINT      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    to_email    TEXT        NOT NULL,
    subject     TEXT        NOT NULL,
    body        TEXT        NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    sent_at     TIMESTAMPTZ
);
CREATE INDEX IF NOT EXISTS mail_outbox_unsent ON mail_outbox (created_at) WHERE sent_at IS NULL;
