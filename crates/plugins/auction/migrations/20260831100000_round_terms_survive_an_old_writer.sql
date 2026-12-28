-- An old writer that omits the frozen terms gets the seller's real ones, not `false` and `0`.
--
-- `20260831090000` added `escrow` and `lead_offset_nanos` with constant defaults, and reasoned that
-- the defaults had to stay so a rolling deploy's older pods — still inserting rounds without naming
-- the new columns — would not fail every write. That reasoning was right about the failure mode and
-- wrong about the cost. The comment there says the price is "a round opened by an old binary
-- mid-deploy records escrow = false"; naming a harm is not the same as accepting it. That round is
-- not transient. It stays open, takes real bids, and settles the winner's money immediately
-- instead of holding it until the buyer confirms the time happened — which is the exact harm the
-- terms freeze exists to prevent, reintroduced through the deploy window.
--
-- A constant default cannot tell "the writer omitted this column" from "the writer said false".
-- Nothing can, while the default is a constant. So the defaults go, the columns stay NOT NULL, and
-- a BEFORE INSERT trigger fills whatever arrived NULL from the seller's listing. The ordering that
-- makes this work is Postgres's own: defaults are applied, then BEFORE triggers run, then
-- constraints are checked — so a column with no default and no supplied value is NULL when the
-- trigger sees it and non-null by the time NOT NULL is enforced.
--
-- A new writer names both columns and the trigger leaves them alone, which is what keeps this a
-- compatibility shim for the deploy window rather than a second source of truth. When no old writer
-- can still be running, the trigger can be dropped and nothing else changes.

ALTER TABLE p_auction.round ALTER COLUMN escrow            DROP DEFAULT;
ALTER TABLE p_auction.round ALTER COLUMN lead_offset_nanos DROP DEFAULT;

CREATE OR REPLACE FUNCTION p_auction.round_terms_from_listing()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    -- Only for columns the INSERT did not name. A writer that says `escrow = false` means it.
    IF NEW.escrow IS NULL OR NEW.lead_offset_nanos IS NULL THEN
        SELECT COALESCE(NEW.escrow,            l.escrow),
               COALESCE(NEW.lead_offset_nanos, l.lead_offset_nanos)
          INTO NEW.escrow, NEW.lead_offset_nanos
          FROM p_auction.listing l
         WHERE l.seller = NEW.seller;
    END IF;
    RETURN NEW;
END;
$$;

DROP TRIGGER IF EXISTS round_terms_from_listing ON p_auction.round;
CREATE TRIGGER round_terms_from_listing
    BEFORE INSERT ON p_auction.round
    FOR EACH ROW
    EXECUTE FUNCTION p_auction.round_terms_from_listing();

COMMENT ON FUNCTION p_auction.round_terms_from_listing() IS
    'Deploy-window shim: fills frozen round terms omitted by a pre-terms-freeze writer from the seller''s listing, so an old pod cannot open a round that silently drops escrow. Droppable once no such writer can run.';
