-- Two-sided double-blind feedback (spec 008, ruling D5 with its D50 amendment; plugin-owned
-- migrations per D70).
--
-- Nothing in another plugin may touch p_feedback, and this plugin touches nothing of theirs
-- (D21.1). It learns who traded from the composition root, which is the only tier that can see
-- both this schema and p_auction.slot.

CREATE SCHEMA IF NOT EXISTS p_feedback;

-- One purchased BILLING BLOCK (D50): one block, one two-sided review pair, whatever the rate's
-- denominator. In this system a billing block is one sold slot, so the block IS the slot and
-- carries its id — both parties already hold that id, and a second identifier would need a
-- mapping nothing provides.
--
-- Created lazily by the first submission. A block nobody reviewed has nothing to reveal, and a
-- pre-created row per sale would be a second place for the truth about who traded to live.
CREATE TABLE IF NOT EXISTS p_feedback.block (
    -- The sold slot's id (p_auction.slot.id). Not a foreign key: plugins never reach into each
    -- other's schemas, and a cross-schema constraint is exactly that reach expressed in DDL.
    block_id     TEXT        PRIMARY KEY,
    seller       TEXT        NOT NULL,
    buyer        TEXT        NOT NULL,
    -- The slot's tag, displayed beside the review (D5). Empty until a sale carries one — the
    -- auction's slot has no tag today, and inventing a source for it is a product decision.
    tag          TEXT        NOT NULL DEFAULT '',
    -- The slot's end. Before it there is nothing to review yet.
    opens_at     TIMESTAMPTZ NOT NULL,
    -- Auto-reveal, AND the end of submission. One instant, because they are the same rule: past
    -- it the counterpart's review is readable, so a submission accepted then would be written by
    -- someone who has already read what they are answering.
    closes_at    TIMESTAMPTZ NOT NULL,
    -- Review weight (D5 + D57). FALSE = a linked-account sale: the sale is unaffected, only the
    -- credit skips it.
    counts       BOOLEAN     NOT NULL DEFAULT TRUE,
    no_weight_reason TEXT,
    -- When the reveal was PROCESSED — the at-most-once claim on announcing it, and nothing else.
    -- It is never consulted when deciding what a reader may see. A `revealed` flag flipped by a
    -- job would make a stalled queue indistinguishable from a pair nobody finished, and hide it
    -- for ever; visibility is derived from `is_revealed` below, so a worker that never runs
    -- delays the announcement and not the reveal.
    --
    -- Set for every revealed pair, including one that carries no weight — where no event is
    -- published, because no public number moved and an event saying otherwise would tell the
    -- seller's watchers that a sale of theirs was excluded.
    announced_at TIMESTAMPTZ,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT block_window_is_forward CHECK (closes_at > opens_at),
    -- "Both parties review each other" has no meaning with one person.
    CONSTRAINT block_two_parties CHECK (seller <> buyer),
    -- D57.2: the seller is told, at the time, WHY. A silent exclusion looks like a bug and
    -- generates a support ticket; a stated one is a rule. The database refuses the silent kind.
    CONSTRAINT block_no_silent_exclusion CHECK (counts OR no_weight_reason IS NOT NULL)
);

-- One review, by one party, about the other.
--
-- `role` is who WROTE it. The PRIMARY KEY is what makes D5's "one block, one review pair" a fact
-- about the database rather than a promise in a handler: two rows per block, ever, and never two
-- from one side.
CREATE TABLE IF NOT EXISTS p_feedback.review (
    block_id     TEXT        NOT NULL REFERENCES p_feedback.block(block_id),
    role         TEXT        NOT NULL CHECK (role IN ('seller', 'buyer')),
    author       TEXT        NOT NULL,
    subject      TEXT        NOT NULL,
    -- 1..5 — the two-sided review shape D5 names. The scale itself is an ENGINEERING DEFAULT (spec
    -- 008 "Open" §2): changing it is this CHECK and `FeedbackPolicy::rating_max`, together.
    rating       SMALLINT    NOT NULL CHECK (rating BETWEEN 1 AND 5),
    comment      TEXT        NOT NULL DEFAULT '',
    -- The canonical fingerprint of the submission that wrote this row. A resubmission of the
    -- IDENTICAL review replays; a different one is refused, because a review that can be edited
    -- after the other side is revealed is the blind defeated from the other direction.
    request_fingerprint TEXT NOT NULL,
    submitted_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (block_id, role)
);

-- The public read: revealed reviews about one subject, newest first.
CREATE INDEX IF NOT EXISTS review_about_subject
    ON p_feedback.review (subject, submitted_at DESC);

-- The reveal sweep's work list: blocks whose announcement is still owed.
CREATE INDEX IF NOT EXISTS block_announcement_due
    ON p_feedback.block (closes_at) WHERE announced_at IS NULL;

-- THE REVEAL RULE, and it exists exactly once.
--
-- Every read path calls this inside its own WHERE clause, so an unrevealed counterpart review is
-- never fetched from Postgres at all — the blind is enforced where the data leaves the database,
-- not in a mapping layer a later refactor can step around.
--
-- `at` is a parameter rather than now() because every decision in this codebase takes an injected
-- clock: a predicate that read the wall clock could not be tested at its own boundary, and the
-- boundary is the whole feature.
--
-- IMMUTABLE is true and load-bearing: the function touches no table and no clock, so the planner
-- may fold it into an index condition instead of re-evaluating it per row.
CREATE OR REPLACE FUNCTION p_feedback.is_revealed(
    submitted  BIGINT,
    closes_at  TIMESTAMPTZ,
    at         TIMESTAMPTZ
) RETURNS BOOLEAN
LANGUAGE sql IMMUTABLE PARALLEL SAFE
AS $fn$
    SELECT submitted >= 2 OR at >= closes_at
$fn$;
