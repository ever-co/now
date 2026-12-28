-- Indexes for `GET /v1/search` over profile cards: find a seller by any part of their handle or
-- name, with the header's autocomplete asking on every keystroke.
--
-- The lookup runs two passes, and each needs its own kind of index:
--
--  * the PREFIX pass (`handle LIKE 'abc%'`, `lower(display_name) LIKE 'abc%'`), ordered and cut at
--    the page. The primary key is a btree under the database's default collation, which can serve
--    neither a LIKE prefix (outside the C locale) nor a byte-order sort. A btree on the column
--    `COLLATE "C"` serves both: the pass reads the first rows of one index range, in order, and
--    stops. Measured on 100k handles: well under a millisecond, where the default-collation index
--    walked 61,000 rows to find 31.
--  * the CONTAINS pass (`LIKE '%abc%'`), for queries of three characters or more. Only a trigram
--    index serves an infix pattern, and trigrams come from `pg_trgm`, a contrib extension that
--    ships with the official Postgres images and is "trusted" (a database owner may create it).
--    Where it cannot be created (a managed host without it, a role without the right), the
--    migration says so and carries on: the lookup still answers correctly, by scanning, and only
--    the index is missing. A migration that FAILED there would take the whole boot down for the
--    sake of a speed-up.
--
-- The extension is created in whatever schema the migrator's search path names first, and the
-- index names its operator class through that schema, so neither depends on the other's path.

CREATE INDEX IF NOT EXISTS profile_handle_c
    ON p_profiles.profile (handle COLLATE "C");
CREATE INDEX IF NOT EXISTS profile_display_name_c
    ON p_profiles.profile ((lower(display_name) COLLATE "C"));

DO $$
DECLARE
    trgm TEXT;
BEGIN
    BEGIN
        CREATE EXTENSION IF NOT EXISTS pg_trgm;
    EXCEPTION WHEN OTHERS THEN
        RAISE NOTICE 'pg_trgm is not available (%): /v1/search matches names inside a word by scanning', SQLERRM;
    END;
    SELECT n.nspname INTO trgm
      FROM pg_extension e
      JOIN pg_namespace n ON n.oid = e.extnamespace
     WHERE e.extname = 'pg_trgm';
    IF trgm IS NOT NULL THEN
        EXECUTE format(
            'CREATE INDEX IF NOT EXISTS profile_handle_trgm ON p_profiles.profile USING gin (handle %I.gin_trgm_ops)',
            trgm);
        EXECUTE format(
            'CREATE INDEX IF NOT EXISTS profile_display_name_trgm ON p_profiles.profile USING gin (lower(display_name) %I.gin_trgm_ops)',
            trgm);
    END IF;
END;
$$;
