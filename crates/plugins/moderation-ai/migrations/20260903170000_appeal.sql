-- The appeal record (D76, D78 §3, D87, D97 §2; spec 019 FR-034).
--
-- 🛑 THIS MIGRATION ADDS NO WAY TO FILE AN APPEAL.
--
-- It holds three things and deliberately not the fourth: the table, the staff read, and the ruling,
-- but not the seller-facing filing surface (D76). While nothing files appeals the queue is correct
-- and EMPTY, and the admin desk says exactly why rather than rendering "no results" and implying a
-- working feature nobody has filed against.
--
-- # Why it lives here and not beside `account`
--
-- By value, with no cross-schema foreign key: `slot_id`, `seller_handle` and `buyer_account_id`
-- are recorded as the strings they were at filing time. That is the same isolation `p_profiles`
-- keeps for handles (D70) — a plugin schema may not depend on another plugin's tables, and the
-- moderation schema is where the human-review lifecycle already lives.
--
-- # The two rules that are structural rather than remembered
--
--   1. NO APPEAL OUTCOME MOVES MONEY (D76 §3, D97 §2). There is no amount column, no ledger
--      reference, and no rail field on this table, so a handler that wanted to pay somebody could
--      not record having done it here. The route that rules on an appeal returns `Effects::none()`
--      and holds no `MoneyCommand` — see `crates/api/src/staff_ops.rs`.
--   2. EVIDENCE IS AN UNVERIFIED ASSERTION (D87). `evidence` stores each link exactly as the
--      seller typed it plus the moment it was submitted — "record the submission, not just the
--      link" — because a URL is not immutable and what staff review may not be what was filed.
--      Nothing anywhere may present it as verified; the API answers `verified: false` on every
--      item, and it is a constant rather than a column so no future write can flip it.
CREATE TABLE p_moderation.appeal (
    id                TEXT        PRIMARY KEY,          -- ULID: sortable, so the record reads in order
    -- What is being appealed, by value.
    slot_id           TEXT        NOT NULL,
    seller_handle     TEXT        NOT NULL,
    buyer_account_id  TEXT        NOT NULL,
    -- Why the money was refused, as the escrow lane recorded it. Free text, from the buyer.
    refusal_reason    TEXT        NOT NULL,
    -- The seller's case (D78 §3): free text plus links. Both are EVIDENCE and are gated by
    -- `evidence.review`, never by `appeal.rule` alone — D82 separates them, and conflating the two
    -- would give every appeal reviewer access to material the ruling deliberately walled off.
    seller_statement  TEXT        NOT NULL DEFAULT '',
    -- [{ "url_as_submitted": "...", "submitted_at": "..." }]. Never a `verified` field: see above.
    evidence          JSONB       NOT NULL DEFAULT '[]'::jsonb,
    -- The ruling. `open` until a holder of `appeal.rule` decides.
    state             TEXT        NOT NULL DEFAULT 'open'
                                  CHECK (state IN ('open', 'upheld', 'declined')),
    ruled_by          TEXT,                             -- the acting account; the audit row is in core
    ruled_at          TIMESTAMPTZ,
    ruling_reason     TEXT,
    -- D97 §2: the seller-side refusal rate counts NET of upheld appeals. Recorded as a fact on the
    -- ruling so D96 §4's demotion arithmetic can honour it, rather than
    -- reconstructing it from the state column and hoping the meaning survived.
    discounts_refusal BOOLEAN     NOT NULL DEFAULT FALSE,
    created_at        TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- The queue order: open first, oldest first. The partial index means the desk's read never scans
-- ruled appeals.
CREATE INDEX appeal_queue ON p_moderation.appeal (created_at, id) WHERE state = 'open';
CREATE INDEX appeal_seller ON p_moderation.appeal (seller_handle, created_at DESC);

-- The filing is immutable; only the ruling columns move. Same trigger idiom as `submission` and
-- the ledger: a record whose subject can be rewritten after the fact is not a record, and an
-- appeal whose evidence could be edited after a ruling would make the ruling unreadable.
CREATE OR REPLACE FUNCTION p_moderation.appeal_immutable() RETURNS trigger AS $$
BEGIN
    IF NEW.id IS DISTINCT FROM OLD.id
       OR NEW.slot_id IS DISTINCT FROM OLD.slot_id
       OR NEW.seller_handle IS DISTINCT FROM OLD.seller_handle
       OR NEW.buyer_account_id IS DISTINCT FROM OLD.buyer_account_id
       OR NEW.refusal_reason IS DISTINCT FROM OLD.refusal_reason
       OR NEW.seller_statement IS DISTINCT FROM OLD.seller_statement
       OR NEW.evidence IS DISTINCT FROM OLD.evidence
       OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
        RAISE EXCEPTION
            'p_moderation.appeal is append-only in its filing: only the ruling columns may change';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER appeal_immutable
    BEFORE UPDATE ON p_moderation.appeal
    FOR EACH ROW EXECUTE FUNCTION p_moderation.appeal_immutable();

CREATE OR REPLACE FUNCTION p_moderation.appeal_no_delete() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'p_moderation.appeal rows are never deleted';
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER appeal_no_delete
    BEFORE DELETE ON p_moderation.appeal
    FOR EACH ROW EXECUTE FUNCTION p_moderation.appeal_no_delete();
