-- Indexes for `GET /v1/search` over listings: a seller with a live listing and no profile card is
-- still findable by handle (the lookup's candidate set is cards UNION listings), so the listing's
-- handle needs the same two indexes the card's has: a btree `COLLATE "C"` for the ordered prefix
-- pass and a trigram index for the contains pass. The reasoning, including why a missing
-- `pg_trgm` is a notice and not a failure, is in the profiles plugin's
-- `20261021120000_search_indexes.sql`; this is the same pair on this plugin's own table.

CREATE INDEX IF NOT EXISTS listing_seller_c
    ON p_auction.listing (seller COLLATE "C");

DO $$
DECLARE
    trgm TEXT;
BEGIN
    BEGIN
        CREATE EXTENSION IF NOT EXISTS pg_trgm;
    EXCEPTION WHEN OTHERS THEN
        RAISE NOTICE 'pg_trgm is not available (%): /v1/search matches handles inside a word by scanning', SQLERRM;
    END;
    SELECT n.nspname INTO trgm
      FROM pg_extension e
      JOIN pg_namespace n ON n.oid = e.extnamespace
     WHERE e.extname = 'pg_trgm';
    IF trgm IS NOT NULL THEN
        EXECUTE format(
            'CREATE INDEX IF NOT EXISTS listing_seller_trgm ON p_auction.listing USING gin (seller %I.gin_trgm_ops)',
            trgm);
    END IF;
END;
$$;
