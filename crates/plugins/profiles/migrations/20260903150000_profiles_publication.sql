-- Publication state for a typed link (D85, AUP §8.1).
--
-- A held display name or bio needs no column: the held bytes are never written to
-- `p_profiles.profile` at all — they live in `p_moderation.submission` until a human decides, and
-- the live row keeps showing the previous value. That is stronger than a flag, because there is no
-- read path that could forget to check one.
--
-- A link cannot work that way. AUP §8.1 holds the DESTINATION, and the seller's list is an ordered
-- set the editor replaces wholesale — dropping a held link from the write would silently truncate
-- the list the seller just submitted and renumber the ones after it. So the row is stored and
-- marked, and both public read paths (`store::profile` and `store::click`) filter on the mark.
--
-- 🛑 `store::click` is the one that matters most, and it is the one a review nearly missed: `/out/{id}`
-- does not merely SHOW a destination, it 302s the visitor to it. An unpublished destination that is
-- merely hidden from the card is still reachable by anyone who has the id.

ALTER TABLE p_profiles.link
    ADD COLUMN published_at TIMESTAMPTZ;

-- Backfill: every link that already exists was submitted under the pre-screening regime and is
-- live on the site right now. Leaving them NULL would un-publish the entire existing corpus in a
-- migration, which is a content deletion wearing a schema change — and the no-removal rule covers
-- data as much as code. New rows are unpublished until a verdict says otherwise, which is the
-- fail-closed default for everything submitted from here on.
UPDATE p_profiles.link SET published_at = now() WHERE published_at IS NULL;

-- The public read path filters on this, so it is worth an index: it is on the seller page, the
-- markdown projection, the OG card and the badge.
CREATE INDEX link_published ON p_profiles.link (handle, position) WHERE published_at IS NOT NULL;
