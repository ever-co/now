-- SPDX-License-Identifier: Apache-2.0
-- The checkout's way back (spec 043 FR-004).
--
-- A seller's own front (app.ever.tech for Ever Tech) sends a buyer to the seller's Ever Now profile
-- to buy, and may ask for the buyer to be offered the way back afterwards. The address it asks for
-- is validated when the checkout is prepared — `https`, no credentials, a DNS host, and an origin
-- that is exactly one of the deployment's return origins — and only the validated value is stored
-- here, beside the `ref` the same link carries.
--
-- It is never handed to the payment rail (the rail returns to Ever Now's own `/pay/return`, D83
-- §4), never authorises anything, and is offered again only while its origin is still one of the
-- deployment's: the read re-checks it, so removing an origin withdraws every way back it gave.
--
-- Bounded and plain in the table itself, so nothing a route forgot to check can store a megabyte
-- or another scheme: at most 1,024 bytes, and `https://` at the front.

ALTER TABLE checkout_intent ADD COLUMN IF NOT EXISTS return_to TEXT;
DO $$
BEGIN
    ALTER TABLE checkout_intent ADD CONSTRAINT checkout_intent_return_to_shape
        CHECK (return_to IS NULL
               OR (octet_length(return_to) <= 1024 AND return_to LIKE 'https://_%'));
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

COMMENT ON COLUMN checkout_intent.return_to IS
    'Where the buyer is offered the way back to after the checkout (spec 043 FR-004): an https '
    'address whose origin was one of the deployment''s return origins when the checkout was '
    'prepared. Never sent to the rail, never authorising, re-checked against the return origins '
    'at every read. Part of the request''s fingerprint, like the ref beside it.';
