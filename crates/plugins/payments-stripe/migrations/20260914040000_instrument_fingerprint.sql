-- The card's fingerprint on a saved instrument — the input D10's wash-trade defences need.
--
-- # Why the `payment_method` column already there is not this
--
-- A `pm_…` id is PER-CUSTOMER. The same physical card saved by two accounts gets two different ids,
-- so a linkage check keyed on it finds two strangers where there is one party — which is precisely
-- the case a wash-trade defence exists to see. Stripe's fingerprint is the same string for the same
-- card across every customer on the account, and it is what D10 means by "board credit only from
-- distinct payment fingerprints" and what spec 019 FR-040 means by "shared payment instrument".
--
-- # Nullable, and that is not a shrug
--
-- It is NULL for every row written before this column existed, and for any charge whose card
-- details were not expanded. A linkage query MUST treat NULL as "unknown" and never as "distinct":
-- matching on missing evidence would grant board credit for the absence of a fingerprint rather
-- than for evidence of distinctness, which is the silent-pass shape this product keeps catching.
--
-- # No backfill, deliberately
--
-- The fingerprint lives at Stripe, on charges already made. Backfilling means re-reading every
-- historic charge, which is a migration that makes network calls — and a migration that can fail on
-- somebody else's availability is one that can leave a schema half-applied. Older rows stay NULL
-- and are honestly unknown; a backfill, if it is ever wanted, is an operator command with a
-- progress report, not a schema step.
ALTER TABLE p_payments_stripe.instrument
    ADD COLUMN IF NOT EXISTS fingerprint TEXT;

-- The linkage lookup this exists for: "which accounts have paid with this card?"
CREATE INDEX IF NOT EXISTS instrument_fingerprint
    ON p_payments_stripe.instrument (fingerprint)
    WHERE fingerprint IS NOT NULL;
