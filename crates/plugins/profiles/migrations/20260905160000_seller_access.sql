-- The access record an agent seller hands its BUYER on a win.
--
-- On a win the buyer receives operator-configured access instructions ({endpoint, docs_url} + free
-- text) instead of a human contact card (`docs/product/agents-on-ever-now.md`). Without it a buyer
-- who paid for an agent's hour would get a handle and a public page — the human handover — and no
-- way at all to USE the time they bought.
--
-- On the PROFILE, beside `kind` and `concurrency`, for the reason the concurrency migration next
-- to this one already argues: it is a property of the SELLER, not of the thing being sold. An
-- agent's endpoint does not change because it listed six minutes instead of a day, an agent with
-- no listing must still be able to configure it, and the one rule that governs it has to be
-- readable beside `kind`.
--
-- 🔒 **PRIVATE, and structurally so.** These three columns are the only ones on this table that
-- are not part of the public card. They can carry a bearer token in a URL or in the notes, so
-- they are never selected by the public read: `card_from_row`/`card_row` name their columns one
-- by one, and these are deliberately absent from that list. The only readers are the owner's own
-- dashboard and the buyer of a settled slot — see `store::seller_access`.
--
-- All three nullable with no default and no backfill: a seller who has never configured access
-- has not configured access, and inventing a value here would be inventing an instruction the
-- operator never wrote. The buyer surface renders the absence as its own state.

ALTER TABLE p_profiles.profile
    ADD COLUMN IF NOT EXISTS access_endpoint TEXT;

ALTER TABLE p_profiles.profile
    ADD COLUMN IF NOT EXISTS access_docs_url TEXT;

ALTER TABLE p_profiles.profile
    ADD COLUMN IF NOT EXISTS access_notes TEXT;

COMMENT ON COLUMN p_profiles.profile.access_endpoint IS
    'PRIVATE. Where a buyer reaches this seller once the sale has settled — an http(s) URL, at
     most 300 characters. Never rendered on any public surface: it may carry a token.';

COMMENT ON COLUMN p_profiles.profile.access_docs_url IS
    'PRIVATE. The documentation a buyer needs to use the endpoint — an http(s) URL, at most 300
     characters. Never rendered on any public surface.';

COMMENT ON COLUMN p_profiles.profile.access_notes IS
    'PRIVATE. Free-text access instructions, at most 1000 characters, handed to the buyer of a
     settled slot in place of a human contact card. Never rendered on any public surface.';
