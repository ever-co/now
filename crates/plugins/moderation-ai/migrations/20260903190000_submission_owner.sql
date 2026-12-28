-- The submission's OWNER, so a human decision survives the subject being re-created (D85 §a).
--
-- # The defect this closes
--
-- A profile link is recorded under the link row's ULID (`subject_kind = 'link'`), because that is
-- what a staff approval has to publish. But that ULID is not stable: `p_profiles.link` rows are
-- replaced wholesale on every save, and identity is preserved only while kind+url survive. Remove
-- a link and add it back and it is a NEW id — so `prior_decision`, keyed on
-- `(surface, subject_id, digest)`, could never find the rejection a reviewer had just written.
-- The submitter re-added the destination, the model was asked again, and a human "no" was
-- relitigated until the model blinked. That is verbatim the failure the replay exists to prevent
-- (spec 019 US3 AC1, and the module docs on `crates/api/src/moderation.rs`).
--
-- The bio lane never had it because its subject IS the handle, so its two keys always agreed. The
-- link lane's keys could not agree by construction.
--
-- # The fix
--
-- Record WHO the submission belongs to — the handle for a card's fields and links, the account for
-- anything account-owned — and let the replay fall back to `(surface, subject_owner, digest)` when
-- the exact subject no longer exists. The exact-subject match still comes first, so nothing about
-- the bio lane changes.
--
-- Nullable, with no backfill: rows written before this column existed have no owner to state, and
-- inventing one would attribute somebody's decision to a subject nobody chose. A NULL owner simply
-- never matches the fallback, which is the behaviour those rows already had.

ALTER TABLE p_moderation.submission
    ADD COLUMN IF NOT EXISTS subject_owner TEXT;

-- The fallback's index. Mirrors `submission_replay` with the owner in the subject's place, so the
-- second lookup costs what the first one does.
CREATE INDEX IF NOT EXISTS submission_replay_owner
    ON p_moderation.submission (surface, subject_owner, digest, created_at DESC);
