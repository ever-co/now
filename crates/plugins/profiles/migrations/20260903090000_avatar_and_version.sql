-- The card grows a picture and a version (spec 018 US4/US6).
--
-- `avatar_key` is an OBJECT KEY, not a URL and not a path. The bytes live in whichever
-- `ever-now-storage-api` provider the composition root installed — the filesystem on a self-host
-- box, S3 elsewhere — and this column names the object, nothing more. Storing a URL here would
-- bake one deployment's storage layout into every seller's row, which is exactly the coupling the
-- storage contract exists to prevent.
--
-- `version` is the cache key for every representation of this profile (018 US6.1: an old share
-- asset stays a historic rendering of its named version, and the canonical page references a new
-- URL). It is bumped by EVERY write that changes what the public card shows — the card fields,
-- the link list, the avatar — which is what makes "the public card updates within one request"
-- something the seller can rely on rather than something the cache decides.
--
-- It starts at 1 rather than 0 so that "this profile has never been saved" and "version zero" are
-- not the same value on the wire; the default covers rows written before this migration.

ALTER TABLE p_profiles.profile
    ADD COLUMN IF NOT EXISTS avatar_key TEXT,
    ADD COLUMN IF NOT EXISTS version    BIGINT NOT NULL DEFAULT 1;

COMMENT ON COLUMN p_profiles.profile.avatar_key IS
    'Storage object key (ever-now-storage-api), never a URL or a filesystem path.';
COMMENT ON COLUMN p_profiles.profile.version IS
    'Bumped by every write that changes the public card. Every representation is keyed on it.';

-- D58''s verification evidence, beside the slot that was always here.
--
-- `verified_at` shipped with the schema and only a Connect-to-verify flow may ever set it. What
-- was missing is WHAT was proved: a username is not an identity, and 018 US4.4 rules that a
-- renamed GitHub account keeps its badge while a NEW holder of the old username does not inherit
-- it. That is only expressible against the provider''s immutable subject id, so the id is stored
-- and the login is stored beside it for display.
ALTER TABLE p_profiles.link
    ADD COLUMN IF NOT EXISTS verified_provider TEXT,
    ADD COLUMN IF NOT EXISTS verified_subject  TEXT,
    ADD COLUMN IF NOT EXISTS verified_login    TEXT;

COMMENT ON COLUMN p_profiles.link.verified_subject IS
    'The provider''s IMMUTABLE account id. A rename follows the subject; a new holder of the old
     username inherits nothing (spec 018 US4.4).';
