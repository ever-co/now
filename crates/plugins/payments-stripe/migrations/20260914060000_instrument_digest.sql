-- The card's identity as a PEPPERED DIGEST, and a constraint that stops the raw one coming back.
--
-- # What was wrong with the column beside this one
--
-- `20260914040000_instrument_fingerprint` added `fingerprint` and the rail wrote Stripe's own
-- `card.fingerprint` into it. That value is exactly what spec 019 FR-043 forbids keeping: board
-- credit must turn on distinct payment fingerprints "without storing/displaying raw instruments or
-- reusable provider identifiers", and Stripe's fingerprint is a reusable provider identifier — their
-- own string, stable across every customer on the account, documented as the way to recognise the
-- same card number across sign-ups. It answered the linkage question correctly and kept the wrong
-- thing at rest to do it.
--
-- # What is kept instead
--
-- HMAC-SHA256 of the fingerprint under a deployment-held pepper (`EVER_NOW_LINKAGE_PEPPER` by default;
-- see `rail::instrument_digest`). Two observations of one card still produce one string, which is
-- the single property linkage needs. Everything else is gone: the value cannot be handed back to
-- Stripe, cannot be correlated against another deployment's rows, and tells a reader of this table
-- nothing about the card.
--
-- A plain SHA-256 would not have done. The space of Stripe fingerprints is enumerable from any
-- Stripe account, so an unkeyed hash is the same identifier with an extra step.
--
-- # Why the old column stays, and why it is now impossible to fill
--
-- It is kept because a migration here never drops a column as a side effect of another change, and
-- because a dropped column is a fact that leaves no trace of having been wrong. It is
-- empty in every environment — every database that ran the migration above did so with no completed
-- checkout in it — so nothing is orphaned by leaving it behind.
--
-- The CHECK makes "we no longer write this" enforceable instead of merely intended. Code drifts;
-- a constraint does not. Any future write of a raw provider identifier into this row fails loudly
-- at the database, which is the one place a mistake of this kind cannot be argued with.
ALTER TABLE p_payments_stripe.instrument
    ADD COLUMN IF NOT EXISTS instrument_digest TEXT;

-- The linkage lookup: "which accounts have paid with this card?", asked in digests.
CREATE INDEX IF NOT EXISTS instrument_digest_lookup
    ON p_payments_stripe.instrument (instrument_digest)
    WHERE instrument_digest IS NOT NULL;

-- Any value already in it is cleared FIRST, and that is the remediation rather than a
-- convenience.
--
-- Every deployment's column is empty — each ran the migration above with no completed checkout in
-- it — but a developer's database, or a CI database that ran an older branch, can hold rows the
-- previous build wrote. The constraint cannot be added over them, so without this the migration
-- fails on exactly the machines where the prohibited value actually exists.
--
-- Clearing it is not a deletion of somebody's work: FR-043 says this value may not be kept, so a
-- row holding one is a row holding something we were never entitled to store. The card's identity
-- is recoverable — it is re-digested from the next charge that instrument makes — and the raw
-- string is not something to preserve while deciding.
UPDATE p_payments_stripe.instrument
   SET fingerprint = NULL
 WHERE fingerprint IS NOT NULL;

-- 🛑 The raw column may never be filled again. NULL is the only value it may hold.
DO $$
BEGIN
    ALTER TABLE p_payments_stripe.instrument
        ADD CONSTRAINT instrument_fingerprint_never_stored CHECK (fingerprint IS NULL);
EXCEPTION
    WHEN duplicate_object THEN NULL;
END
$$;
