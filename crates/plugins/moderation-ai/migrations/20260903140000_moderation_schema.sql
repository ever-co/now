-- The moderation record (D14, D85, AUP §8.1/§8.2/§8.4, spec 019 FR-016…FR-023).
--
-- Three tables, and the split between them is the design:
--
--   submission — WHAT was submitted, BY VALUE, with a digest. Immutable content.
--   screen     — WHAT THE MODEL SAID about it, once, with the versions that produced it.
--   review     — WHAT A HUMAN OWES on it: a tier, a deadline, and eventually a decision.
--
-- A submission carries its content by value rather than pointing at the live row it would become.
-- That is not redundancy: without it, "approve submission A" means "publish whatever the live row
-- happens to hold now", so filing bio A (held), then bio B (held), then approving A would publish
-- B's bytes under A's decision. Spec 019 US3 AC5 rules that out in as many words — "approval of an
-- old version cannot publish the edited bytes" — and the only way to honour it is to keep the bytes.
--
-- 🛑 There is no DELETE path and no UPDATE of `content`. A moderation record whose subject could be
-- rewritten afterwards is not a record, and AUP §8.2 promises every automated verdict is logged and
-- reviewable.

CREATE SCHEMA IF NOT EXISTS p_moderation;

-- ─────────────────────────────────────────────────────────────────────────────────────────────
-- One immutable submitted version.
--
-- `state` is the whole lifecycle:
--   published  — screened `pass`; the owning feature published it in the same transaction.
--   held       — screened anything else; awaiting a human (AUP §8.1 strict hold).
--   approved   — a `moderation.review` holder cleared it; the owning feature published it.
--   rejected   — a holder refused it; it stays unpublished, with a reason.
--   superseded — the submitter filed a newer version for the same surface+subject. This is the
--                compare-and-set: a superseded version can never be approved into publication.
-- ─────────────────────────────────────────────────────────────────────────────────────────────
CREATE TABLE p_moderation.submission (
    id           TEXT        PRIMARY KEY,          -- ULID: sortable, so the record reads in order
    surface      TEXT        NOT NULL CHECK (surface IN (
                     'profile.display_name', 'profile.bio', 'handle', 'tag.name',
                     'profile.link', 'feedback.text')),
    subject_kind TEXT        NOT NULL,             -- 'handle' | 'tag' | 'link' | 'account'
    subject_id   TEXT        NOT NULL,             -- the handle, the slug, the link id
    content      TEXT        NOT NULL,             -- BY VALUE. This is what a decision publishes.
    digest       TEXT        NOT NULL,             -- SHA-256 of the content, hex
    state        TEXT        NOT NULL CHECK (state IN (
                     'published', 'held', 'approved', 'rejected', 'superseded')),
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    settled_at   TIMESTAMPTZ                       -- when it left `held`
);

CREATE INDEX submission_subject
    ON p_moderation.submission (surface, subject_id, created_at DESC);

-- At most ONE open version per surface+subject. Filing a new one supersedes the old one first, so
-- this index is what makes "the pending revision" a single well-defined thing rather than a race.
CREATE UNIQUE INDEX submission_one_open
    ON p_moderation.submission (surface, subject_id) WHERE state = 'held';

-- The replay index (spec 019 US3 AC1: "replay returns the existing decision"). A resubmission of
-- bytes a human already ruled on must not go back to the model — it would spend money to ask a
-- question that has an answer, and could get a different one.
CREATE INDEX submission_replay
    ON p_moderation.submission (surface, subject_id, digest, created_at DESC);

-- The content and its identity are immutable; only the lifecycle columns move. Enforced in the
-- database rather than by care, using the ledger's trigger idiom: a record a compromised staff
-- account (or a careless migration) can rewrite is not a record.
CREATE OR REPLACE FUNCTION p_moderation.submission_immutable() RETURNS trigger AS $$
BEGIN
    IF NEW.id IS DISTINCT FROM OLD.id
       OR NEW.surface IS DISTINCT FROM OLD.surface
       OR NEW.subject_kind IS DISTINCT FROM OLD.subject_kind
       OR NEW.subject_id IS DISTINCT FROM OLD.subject_id
       OR NEW.content IS DISTINCT FROM OLD.content
       OR NEW.digest IS DISTINCT FROM OLD.digest
       OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
        RAISE EXCEPTION
            'p_moderation.submission is append-only in its content: only state and settled_at may change';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER submission_immutable
    BEFORE UPDATE ON p_moderation.submission
    FOR EACH ROW EXECUTE FUNCTION p_moderation.submission_immutable();

CREATE OR REPLACE FUNCTION p_moderation.submission_no_delete() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'p_moderation.submission rows are never deleted';
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER submission_no_delete
    BEFORE DELETE ON p_moderation.submission
    FOR EACH ROW EXECUTE FUNCTION p_moderation.submission_no_delete();

-- ─────────────────────────────────────────────────────────────────────────────────────────────
-- What the screen said. One row per submission (FR-017: screened once per policy/model version).
--
-- `policy_version` is a digest of the RENDERED policy prefix, so two deployments screening against
-- different embargo lists cannot record the same version. `model` is what the gateway says actually
-- answered, which is not necessarily what we asked for — recording the asked-for slug would make an
-- unexpected route invisible.
-- ─────────────────────────────────────────────────────────────────────────────────────────────
CREATE TABLE p_moderation.screen (
    submission_id  TEXT        PRIMARY KEY REFERENCES p_moderation.submission (id),
    verdict        TEXT        NOT NULL CHECK (verdict IN ('pass', 'fail', 'unsure', 'unavailable')),
    categories     TEXT[]      NOT NULL DEFAULT '{}',   -- AUP section codes, e.g. {3.1,5.4}
    failure_class  TEXT,                                -- set iff verdict = 'unavailable'
    model          TEXT        NOT NULL,
    provider       TEXT,
    policy_version TEXT        NOT NULL,
    latency_ms     INTEGER,
    at             TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- An `unavailable` row without a class, or a class on a verdict that is not `unavailable`,
    -- would make the alert unreadable in exactly the case it exists for.
    CONSTRAINT screen_failure_class_iff_unavailable CHECK (
        (verdict = 'unavailable') = (failure_class IS NOT NULL)
    )
);

-- "When did the screen last actually answer?" — the number the admin desk shows beside the queue,
-- so an empty queue and a dead screen never look the same (D85 §3).
CREATE INDEX screen_answered ON p_moderation.screen (at DESC) WHERE verdict <> 'unavailable';

-- ─────────────────────────────────────────────────────────────────────────────────────────────
-- What a human owes. One row per held submission.
--
-- `priority` is the tier D85 §c and AUP §8.4 publish: 0 for the four manifestly-illegal categories
-- (§3.1, §3.2, §3.8, §3.9) with a hard 24-hour deadline, 1 for everything else. `due_at` is stored
-- rather than derived so the deadline a row was created under survives a later policy change.
-- ─────────────────────────────────────────────────────────────────────────────────────────────
CREATE TABLE p_moderation.review (
    submission_id TEXT        PRIMARY KEY REFERENCES p_moderation.submission (id),
    priority      SMALLINT    NOT NULL CHECK (priority IN (0, 1)),
    due_at        TIMESTAMPTZ NOT NULL,
    state         TEXT        NOT NULL CHECK (state IN ('open', 'approved', 'rejected', 'superseded')),
    decided_by    TEXT,                             -- the acting account; the audit row is in core
    decided_at    TIMESTAMPTZ,
    reason        TEXT,                             -- required on a rejection, for AUP §9's appeal
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- The queue order is deterministic (FR-023: due/severity/created/id), and the partial index means
-- the queue read never scans decided rows.
CREATE INDEX review_queue
    ON p_moderation.review (priority, due_at, created_at, submission_id) WHERE state = 'open';
