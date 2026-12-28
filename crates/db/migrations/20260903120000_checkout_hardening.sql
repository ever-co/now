-- Two controls the checkout shipped without, and one index the sweep needed.
--
-- 1. `failed_attempts` — a prepared payment in `requires_payment_method` accepts an unlimited
--    number of confirmations with different cards, so ONE checkout is a card-testing rig however
--    tightly preparation is rate limited. The booking counts failures here and cancels the
--    payment past `MAX_FAILED_PAYMENT_ATTEMPTS`.
--
-- 2. The per-address limit's key. `normalise_email` is `trim().to_lowercase()`, so `a+1@x.com`
--    and `a+2@x.com` are five distinct keys each — the limit counted addresses, not people. The
--    count is now taken over the sub-address-stripped form, and this expression index is what
--    keeps that a lookup rather than a scan. `regexp_replace/3` is IMMUTABLE, so it may be
--    indexed; the expression here and the one in `store::recent_by_email` must stay identical.
--
-- 3. `checkout_intent_open` covers `('pending', 'superseding')`, but the sweep's working set is
--    `('pending', 'superseding', 'refused')` — a refused row is where the belt-and-braces void
--    re-queue lives. The original index is left in place (it still serves narrower queries).

ALTER TABLE checkout_intent
    ADD COLUMN IF NOT EXISTS failed_attempts INT NOT NULL DEFAULT 0;

CREATE INDEX IF NOT EXISTS checkout_intent_by_rate_key
    ON checkout_intent (regexp_replace(buyer_email, '\+[^@]*@', '@'), created_at);

CREATE INDEX IF NOT EXISTS checkout_intent_open_v2
    ON checkout_intent (created_at) WHERE state IN ('pending', 'superseding', 'refused');
