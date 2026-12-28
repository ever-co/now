-- Capability scopes, their audit, and the staff second factor (D82, D97, D99, D26, D88).
--
-- These are CORE tables, not a plugin schema. A plugin that could grant itself a scope would make
-- D82 section 2's escalation guard decorative, and `crates/auth` is where the workspace already
-- declares capability scopes belong (its own package description says so).
--
-- The vocabulary is closed in TWO places that cannot drift apart.
--
-- `ever_now_auth::Scope` is a Rust enum, so an unknown scope cannot be NAMED in code (spec 011
-- FR-023: unknown or deprecated scopes fail closed). The CHECK below is the same list, so an
-- unknown scope cannot be STORED either -- including by the hand-written bootstrap, which is the
-- one writer with no code path in front of it. Adding a tenth scope is a migration plus an enum
-- variant, deliberately: a new capability is an act, not a string somebody typed.
--
-- Nine scopes. The first four are D26 section 3. Four more come from other rulings (D76 appeals --
-- deliberately NOT `refund.issue`; D78/D87 evidence; D82 payout tier; D82 section 2 grant
-- administration, which must be implied by no other scope). The ninth is D88's released-handle
-- capability: releasing a handle reassigns an identity URL to a different person, so it is a
-- distinct capability with an audit row (D82 section 3), and the log is the point of it.
-- Spec 011 spells its action `identity.handle.release_retired@1`;
-- `handle.release` is the scope that admits it.

CREATE TABLE IF NOT EXISTS account_scope (
    account_id  TEXT        NOT NULL REFERENCES account (id),
    scope       TEXT        NOT NULL CHECK (scope IN (
                    'moderation.review', 'refund.issue', 'ledger.read', 'account.suspend',
                    'appeal.rule', 'evidence.review', 'payout.promote', 'scope.grant',
                    'handle.release')),
    granted_by  TEXT        NOT NULL REFERENCES account (id),
    granted_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    revoked_at  TIMESTAMPTZ,
    revoked_by  TEXT        REFERENCES account (id),
    PRIMARY KEY (account_id, scope)
);

-- One CURRENT row per (account, scope), never a DELETE: the no-removal rule applies to data as
-- much as to code, and a revoked grant that vanished would take its own history with it.
-- Revocation sets `revoked_at`/`revoked_by`; a re-grant clears them and rewrites the grantor.
-- The recoverable SEQUENCE of grants and revocations is `staff_audit`, below -- that is where the
-- history lives, and it is append-only for exactly that reason.
CREATE INDEX IF NOT EXISTS account_scope_live ON account_scope (account_id) WHERE revoked_at IS NULL;

-- The audit (D82 section 3, spec 019 US7 AC5).
--
-- `scope` is the scope RELIED ON, in its own column, so "which capability admitted this" is a
-- query rather than a reconstruction. It is deliberately NOT constrained to the list above: the
-- audit is history, and a scope retired from the vocabulary must not become unrecordable -- or,
-- worse, unreadable back.
--
-- DENIALS are recorded too, with outcome = 'denied'. D82 section 3 asks for the actions; the
-- denial is the row that matters most, and spec 011 FR-059 requires an attempt record for every
-- authenticated denial. An unauthenticated probe writes nothing: there is no actor to attribute it
-- to, and inventing one would be a lie in the log.
--
-- `detail` never carries a secret -- no token, no TOTP code, no recovery code, and never the body
-- of held content (the submission id points at it).
CREATE TABLE IF NOT EXISTS staff_audit (
    id          TEXT        PRIMARY KEY,
    actor_id    TEXT        NOT NULL REFERENCES account (id),
    scope       TEXT        NOT NULL,
    action      TEXT        NOT NULL,
    target_kind TEXT        NOT NULL,
    target_id   TEXT        NOT NULL,
    outcome     TEXT        NOT NULL CHECK (outcome IN ('allowed', 'denied')),
    detail      JSONB       NOT NULL DEFAULT '{}'::jsonb,
    at          TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS staff_audit_actor  ON staff_audit (actor_id, at DESC);
CREATE INDEX IF NOT EXISTS staff_audit_target ON staff_audit (target_kind, target_id, at DESC);

-- Append-only, enforced the way the ledger already enforces it (a rule that RAISES, not a
-- permission grant: permissions vary by deployment, and a self-hoster connecting as the owning
-- role would silently lose the guarantee). An audit table a compromised staff account can edit is
-- not an audit table.
CREATE OR REPLACE FUNCTION staff_audit_immutable() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION
        'staff_audit is append-only: % on % is not permitted. Append a correcting row instead.',
        TG_OP, TG_TABLE_NAME;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS staff_audit_no_edit ON staff_audit;
CREATE TRIGGER staff_audit_no_edit
    BEFORE UPDATE OR DELETE ON staff_audit
    FOR EACH ROW EXECUTE FUNCTION staff_audit_immutable();

-- The second factor (D97 section 1, D99 section 1).
--
-- D12's rationale is "no passwords anywhere: nothing to leak, nothing to reset", and every other
-- secret column in this schema holds a SHA-256 of a 256-bit random value. A TOTP seed breaks both
-- halves: verification needs the plaintext, so it cannot be hashed. D97 amends D12 in scope rather
-- than overturning it and names the three compensations, all of which are here: encryption at rest
-- with a key OUTSIDE the database, recovery codes stored hashed, and enrolment before effect.
--
-- The AAD is the account id (applied in `ever_now_auth::totp`): a ciphertext lifted from one row
-- and pasted into another fails to decrypt, so an attacker with database writes cannot move a
-- factor they control onto an account they do not.
CREATE TABLE IF NOT EXISTS account_totp (
    account_id       TEXT        PRIMARY KEY REFERENCES account (id),
    secret_cipher    BYTEA       NOT NULL,   -- XChaCha20-Poly1305 over the 20-byte seed
    secret_nonce     BYTEA       NOT NULL,   -- 24 bytes, fresh per write
    key_id           TEXT        NOT NULL,   -- which key encrypted it; makes rotation possible
    -- NULL until the recovery codes have been shown AND acknowledged (D99 section 1). This is the
    -- flag `require_scope` reads, so a granted scope is INERT until enrolment completes.
    enrolled_at      TIMESTAMPTZ,
    -- Replay defence: the time step a code was last accepted at. Advanced by a compare-and-set,
    -- never by a read-then-write -- two requests carrying one intercepted code would both pass a
    -- read-then-write, which turns the plus/minus-one skew window into a 90-second replay window.
    last_used_step   BIGINT,
    -- Which set of recovery codes is current. Re-enrolment mints a new set id; codes from an
    -- older set are refused WITHOUT deleting them, because the no-removal rule covers data.
    recovery_set_id  TEXT,
    -- Brute-force bound. Six digits over a three-step window is 3 in 10^6 per guess, and an
    -- attacker who has taken a mailbox already has the session to guess from. The lockout is
    -- SHARED by code verification and recovery-code use, so an attacker does not get two budgets,
    -- and it EXPIRES rather than latching: with one person holding every scope (D97 section 1.3),
    -- a permanent lock is itself the outage.
    failed_attempts  INTEGER     NOT NULL DEFAULT 0,
    locked_until     TIMESTAMPTZ,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Recovery codes: hashed, single-use, and superseded rather than deleted.
--
-- They CAN be hashed (unlike the seed), so they are -- SHA-256 unsalted, on the same reasoning the
-- rest of this schema uses and only because the preimage is 160 bits from the OS RNG. A short,
-- human-chosen code behind an unsalted hash would be offline-brute-forceable; the entropy is what
-- makes the hash choice sound, and `ever_now_auth::totp::mint_recovery_code` is where it is fixed.
--
-- D99 section 1: the codes live in the account holder's password manager and on paper, not in the
-- deployment's secret store, not here. A recovery path that shares a failure mode with the thing it
-- recovers is not a recovery path.
CREATE TABLE IF NOT EXISTS account_recovery_code (
    account_id    TEXT        NOT NULL REFERENCES account (id),
    code_hash     TEXT        NOT NULL,
    set_id        TEXT        NOT NULL,
    used_at       TIMESTAMPTZ,
    superseded_at TIMESTAMPTZ,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (account_id, code_hash)
);
CREATE INDEX IF NOT EXISTS account_recovery_code_live
    ON account_recovery_code (account_id, set_id)
    WHERE used_at IS NULL AND superseded_at IS NULL;

-- Sessions gain an AUDIENCE, not a staff bit.
--
-- Spec 019 US7 AC2 and FR-032 are verbatim: "There is no `is_staff`, `staff` role, role tier or
-- `Principal::Staff` shortcut." So this column is NOT authority -- authority derives only from
-- `account_scope`. It records WHICH ORIGIN minted the session, which is what makes D26 section 4's
-- separate-origin boundary structural: a session created on the public origin can never become
-- staff-grade, whatever grants its account later receives.
ALTER TABLE session ADD COLUMN IF NOT EXISTS audience TEXT NOT NULL DEFAULT 'public';
ALTER TABLE session DROP CONSTRAINT IF EXISTS session_audience_check;
ALTER TABLE session ADD CONSTRAINT session_audience_check CHECK (audience IN ('public', 'admin'));

-- Set when THIS session presented the second factor. Cleared on every session of an account
-- whenever that account's seed is rewritten, so a session that recovered cannot inherit authority
-- over a factor it has never seen.
ALTER TABLE session ADD COLUMN IF NOT EXISTS totp_verified_at TIMESTAMPTZ;

-- Suspension (D78 section 2, scope `account.suspend`).
--
-- The columns the capability acts on. Whether a suspension is ENFORCED, and on which lanes, is the
-- enforcement lane's to wire; the record of who suspended whom, when and why belongs with identity
-- and is written by the audited staff action.
ALTER TABLE account ADD COLUMN IF NOT EXISTS suspended_at     TIMESTAMPTZ;
ALTER TABLE account ADD COLUMN IF NOT EXISTS suspended_reason TEXT;
ALTER TABLE account ADD COLUMN IF NOT EXISTS suspended_by     TEXT REFERENCES account (id);

-- Bootstrap (D82 section 4).
--
-- The first grant has no self-service writer, by construction: `scope.grant` is implied by no
-- other scope, so nobody can grant it without already holding it. It is done BY HAND, once, and
-- the runbook lives beside this file so it cannot be separated from the schema it depends on:
--
--     crates/db/bootstrap/staff_scope_bootstrap.sql
--
-- It is executable and TESTED (`crates/db/tests/staff_bootstrap.rs`), because a runbook nobody
-- runs until the day it matters is a runbook nobody has ever seen work. It grants every scope to
-- one address, `granted_by` ITSELF (there is no prior grantor and inventing one would be a lie in
-- the audit), and writes one `staff_audit` row per grant -- spec 019 US7 AC5 says grant
-- administration may not "disappear from the audit", and the bootstrap is grant administration.
--
-- The grant is INERT until that account enrols a factor at now-admin.ever.co. That is the intended
-- sequence, and it is what makes D97 section 1's "the first grant creates the unprotected
-- privileged account this exists to prevent" impossible here.
