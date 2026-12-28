-- The 15-minute handle soft-hold's lookup (spec 007 US3).
--
-- `store::handle_held_by_other` asks, on every signed-out rank claim, whether another buyer's
-- pending intent already holds the handle being claimed. Without an index that is a scan of the
-- whole checkout table filtered down to a handful of open claim rows; this partial index over the
-- exact set the query names — pending CLAIM intents, keyed by handle and age — keeps it a lookup.
--
-- Partial on `state = 'pending'` and `kind = 'claim'` because that is the only state and kind the
-- hold consults: a booked, refused or expired intent holds nothing, and a bid names no handle. The
-- `created_at` trailing column serves the window predicate (`created_at > since`) without a second
-- read.
CREATE INDEX IF NOT EXISTS checkout_intent_handle_hold
    ON checkout_intent (handle, created_at)
    WHERE kind = 'claim' AND state = 'pending' AND handle IS NOT NULL;
