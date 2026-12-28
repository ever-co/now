-- Corrects the `request_fingerprint` column comment: the fingerprint covers the UTC DAY too, and
-- 20260831070000's comment did not say so.
--
-- A NEW migration rather than an edit to that one: the column comment lives in the database, so a
-- database that applied 20260831070000 only gets the corrected text from a migration that sets it.

COMMENT ON COLUMN p_ranks.claim_key.request_fingerprint IS
    'Canonical versioned fingerprint of the claim this key was spent on (ever_now_core::idempotency): '
    'domain, seller, tag, locale, market, UTC DAY, amount and currency — the board position, the '
    'day''s board it sits on, and its price. The day is covered because it is part of '
    'p_ranks.claim''s primary key: tomorrow''s claim on the same board at the same price is a '
    'different purchase, and a key reused for a standing daily buy would otherwise be answered '
    '"claimed" every day while buying nothing. Compared before the stored response is returned; a '
    'mismatch is a refusal, not a replay. The sentinel v0:claimed-before-fingerprints marks a key '
    'claimed before this column existed.';
