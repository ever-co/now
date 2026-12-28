-- `p_ranks.tag_name`: every tag that has ever carried a rank, once — what `GET /v1/search` matches
-- tags against.
--
-- # Why a table, when a tag is a column on a claim
--
-- There is still no tag TABLE in the product sense: a board exists exactly when somebody has paid
-- onto it (D61), and nothing here mints one. This is an index of names the claims already wrote,
-- kept by the claims themselves. Answering "which tags contain this text" with
-- `SELECT DISTINCT tag FROM p_ranks.claim WHERE tag LIKE …` reads every claim of every
-- matching tag to return a handful of names: measured on the 100k corpus (250,000 claims, 2,000
-- tags), 240 ms for one keystroke of the header's autocomplete. One row per tag answers the same
-- question from a few thousand rows.
--
-- # Kept by a trigger, not by the writer
--
-- `place_claim` is not the only writer: the corpus seeder inserts claims directly, and a registry
-- that only the live path maintained would miss every seeded tag. An AFTER INSERT trigger sees
-- every claim row whatever wrote it, and does nothing but remember the name: `ON CONFLICT DO
-- NOTHING`, so a top-up (an UPDATE) and a repeat tag cost nothing. Nothing ever deletes a claim, so
-- nothing has to delete a name.

CREATE TABLE IF NOT EXISTS p_ranks.tag_name (
    tag TEXT PRIMARY KEY
);

INSERT INTO p_ranks.tag_name (tag)
SELECT DISTINCT tag FROM p_ranks.claim
ON CONFLICT (tag) DO NOTHING;

CREATE OR REPLACE FUNCTION p_ranks.remember_tag_name()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    INSERT INTO p_ranks.tag_name (tag) VALUES (NEW.tag) ON CONFLICT (tag) DO NOTHING;
    RETURN NEW;
END;
$$;

DROP TRIGGER IF EXISTS claim_remembers_tag_name ON p_ranks.claim;
CREATE TRIGGER claim_remembers_tag_name
    AFTER INSERT ON p_ranks.claim
    FOR EACH ROW
    EXECUTE FUNCTION p_ranks.remember_tag_name();

-- The search's prefix pass (`tag LIKE 'abc%'`, in byte order): a btree under the database's
-- default collation can serve neither, and one `COLLATE "C"` serves both. The contains pass reads
-- this small table whole, which is the point of having it.
CREATE INDEX IF NOT EXISTS tag_name_c ON p_ranks.tag_name (tag COLLATE "C");

COMMENT ON TABLE p_ranks.tag_name IS
    'Every tag that has carried a rank, once, kept by the claim_remembers_tag_name trigger: the name index GET /v1/search matches tags against. Not a list of boards; a board exists only where a claim does.';
