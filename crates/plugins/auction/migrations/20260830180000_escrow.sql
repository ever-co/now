-- Escrow — "paid after work" (spec 005, rulings D40/D25).
--
-- Escrow is a DEFERRED SETTLE, never a new money primitive. These columns carry what the
-- deferred settle needs and what the release gate decides on.

ALTER TABLE p_auction.listing
    ADD COLUMN IF NOT EXISTS escrow BOOLEAN NOT NULL DEFAULT FALSE;

-- The slot grows the release lifecycle. 'none' = settled at sale (escrow off).
ALTER TABLE p_auction.slot
    ADD COLUMN IF NOT EXISTS release_state TEXT NOT NULL DEFAULT 'none'
        CHECK (release_state IN ('none', 'pending', 'released', 'disputed', 'refunded')),
    ADD COLUMN IF NOT EXISTS release_at TIMESTAMPTZ,
    -- What the deferred Settle needs, carried on the slot because the round is closed by then:
    -- the capture reference and the exact charged amount (bid + buyer fee, D32).
    ADD COLUMN IF NOT EXISTS capture_ref TEXT,
    ADD COLUMN IF NOT EXISTS charged_minor BIGINT,
    -- The refusal record: a refusal is an objection with a consequence (D40.2). Who refused is
    -- the slot's buyer; when and why are stored, and the record survives resolution.
    ADD COLUMN IF NOT EXISTS disputed_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS dispute_note TEXT,
    ADD COLUMN IF NOT EXISTS resolved_at TIMESTAMPTZ;

CREATE INDEX IF NOT EXISTS slot_release_due
    ON p_auction.slot (release_at) WHERE release_state = 'pending';
