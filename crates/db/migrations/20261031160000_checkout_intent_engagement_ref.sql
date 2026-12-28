-- SPDX-License-Identifier: Apache-2.0
-- The checkout's opaque `ref` (spec 033 FR-009).
--
-- A "buy more on Ever Now" link from an Ever Ops instance may carry an opaque reference to the
-- engagement it came from. The checkout intent stores it as given and the booking copies it into
-- the sale's `time.slot_won.engagement_ref`, so the integrator can file the new block under the
-- engagement it already runs. It is never rendered to anybody and never authorises anything: it
-- is not part of the request's fingerprint, it names no account and no price, and a wrong one
-- files a sale under the wrong engagement in the integrator's own records and nowhere else.
--
-- Bounded and plain in the table itself (at most 64 of `[A-Za-z0-9-]`), so nothing the route
-- forgot to check can put markup, a separator or a megabyte into an event every endpoint keeps.

ALTER TABLE checkout_intent ADD COLUMN IF NOT EXISTS engagement_ref TEXT;
DO $$
BEGIN
    ALTER TABLE checkout_intent ADD CONSTRAINT checkout_intent_engagement_ref_shape
        CHECK (engagement_ref IS NULL OR engagement_ref ~ '^[A-Za-z0-9-]{1,64}$');
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;
