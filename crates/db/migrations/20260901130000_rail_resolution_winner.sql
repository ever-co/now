-- A refund has exactly one terminal outcome.
--
-- `money.refund_settled` and `money.refund_failed` are intentionally different ledger kinds, so
-- ledger idempotency cannot make contradictory facts mutually exclusive. The winner belongs on
-- the originating rail-call row and is claimed in the same transaction as the terminal ledger
-- entry. A rollback therefore releases the claim for redelivery; a commit makes every conflicting
-- fact observable as a conflict instead of posting a second debit from `refunds:pending`.

ALTER TABLE ever_now_rail_call
    ADD COLUMN IF NOT EXISTS resolution_kind TEXT;

ALTER TABLE ever_now_rail_call
    ADD COLUMN IF NOT EXISTS resolved_at TIMESTAMPTZ;

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1
          FROM pg_constraint
         WHERE conname = 'ever_now_rail_call_resolution_kind'
           AND conrelid = 'ever_now_rail_call'::regclass
    ) THEN
        ALTER TABLE ever_now_rail_call
            ADD CONSTRAINT ever_now_rail_call_resolution_kind
            CHECK (resolution_kind IS NULL OR resolution_kind IN ('refund_settled', 'refund_failed'));
    END IF;
END
$$;

ALTER TABLE ever_now_rail_call
    ADD CONSTRAINT ever_now_rail_call_resolution_pair
    CHECK ((resolution_kind IS NULL) = (resolved_at IS NULL));
