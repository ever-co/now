-- Scale-test corpus tables.
--
-- Deliberately separate from the product's real tables: those belong to their plugins, and this
-- corpus must be buildable and droppable without touching them. When each plugin ships its own
-- schema, its seeder generates into that schema and these tables retire.
--
-- The shapes mirror what the board and profile queries will actually do — join, filter by tag,
-- order by amount, take the top N — so an EXPLAIN against this corpus is informative rather than
-- decorative.

CREATE TABLE IF NOT EXISTS seed_tag (
    id   BIGSERIAL PRIMARY KEY,
    slug TEXT NOT NULL UNIQUE
);

CREATE TABLE IF NOT EXISTS seed_profile (
    id          BIGSERIAL PRIMARY KEY,
    handle      TEXT   NOT NULL UNIQUE,
    -- 'human' or 'agent'. Public surfaces must disclose which, so boards filter on it.
    kind        TEXT   NOT NULL,
    -- Minor units. Money is never a float, not even in a fixture.
    rate_minor  BIGINT NOT NULL
);

CREATE TABLE IF NOT EXISTS seed_claim (
    id           BIGSERIAL PRIMARY KEY,
    tag_id       BIGINT NOT NULL REFERENCES seed_tag(id),
    profile_id   BIGINT NOT NULL REFERENCES seed_profile(id),
    amount_minor BIGINT NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS seed_bid (
    id           BIGSERIAL PRIMARY KEY,
    profile_id   BIGINT NOT NULL REFERENCES seed_profile(id),
    amount_minor BIGINT NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- The index the tag board depends on: "top claims for this tag, highest first".
-- Without it the board does a sequential scan plus a sort over a quarter-million rows, which is
-- exactly the difference an empty database cannot show you.
CREATE INDEX IF NOT EXISTS seed_claim_tag_amount
    ON seed_claim (tag_id, amount_minor DESC);

CREATE INDEX IF NOT EXISTS seed_bid_profile_amount
    ON seed_bid (profile_id, amount_minor DESC);
