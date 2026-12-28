-- One row per COUNTED click-through of a profile link (D33 §5, D45 §1).
--
-- `p_profiles.link.clicks` was a bare counter: every GET on `/out/{id}` added one, with no record
-- of when, and no way to tell one visitor reloading from sixty visitors arriving. A counter cannot
-- answer "how many in the last seven days", and it cannot dedupe — both are things a seller who
-- paid for a rank is owed, because the click-through is the telemetry that proves the rank's value
-- (D33 §5: "the outbound click is instrumented, not obstructed").
--
-- So the click becomes a row. The counter STAYS, and the two agree from this migration on: a click
-- that is counted inserts a row here AND bumps `clicks` in the same transaction, and a click that
-- is deduplicated does neither. `clicks` remains the all-time total because the clicks recorded
-- before this migration have no rows — deriving the total from this table would silently zero
-- every seller's history, which the no-removal rule forbids for data as much as for code. "Last
-- seven days" derives from here, where there is nothing older to lose.
--
-- What a row is NOT: an address, a user agent, a referrer, or a visitor identity. `visitor` is a
-- day-scoped hash of what the request carried, kept only so a reload inside the dedupe window
-- reads as one click; it changes every UTC day by construction, so it cannot follow anybody across
-- days, and it never leaves this table (spec 018 FR-066/FR-071: sellers never receive per-visitor
-- records). NULL means the caller chose not to dedupe by visitor at all.
--
-- No foreign key to `p_profiles.link`, on purpose: `store::replace_links` rewrites the seller's
-- list by DELETE + INSERT and preserves ids by value, and a cascading key would erase a link's whole
-- history every time its owner reordered the card. `handle` is denormalised beside `link_id` for
-- the same reason the link row carries it — the seller is the read path the dashboard needs, and
-- a click's seller does not change after the fact.

CREATE TABLE p_profiles.link_click (
    id         BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    link_id    TEXT NOT NULL,
    handle     TEXT NOT NULL,
    clicked_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    visitor    TEXT
);

COMMENT ON TABLE p_profiles.link_click IS
    'One row per COUNTED click-through of /out/{id}. No address, agent, referrer or identity.';
COMMENT ON COLUMN p_profiles.link_click.visitor IS
    'Day-scoped hash for the dedupe window only. Rotates every UTC day; never exposed.';

-- The dedupe read (`link_id, visitor, clicked_at`), the burst read (`link_id, clicked_at`) and the
-- owner's seven-day read (`handle, clicked_at`). All three are bounded by time, so the trailing
-- `clicked_at` is what keeps each of them a short range scan as the table grows.
CREATE INDEX link_click_by_link    ON p_profiles.link_click (link_id, clicked_at DESC);
CREATE INDEX link_click_by_visitor ON p_profiles.link_click (link_id, visitor, clicked_at DESC);
CREATE INDEX link_click_by_handle  ON p_profiles.link_click (handle, clicked_at DESC);
