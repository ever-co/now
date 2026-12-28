-- SPDX-License-Identifier: Apache-2.0
-- The checkout's fourth kind: `purchase`, one offer of a fixed-price listing (spec 037 FR-011).
--
-- A purchase is priced by the SELLER, not by the buyer, so it carries no buyer-chosen amount: the
-- quote is computed when the checkout is created and frozen here, whole — list price, hours or
-- block, discount, price, buyer fee, total, currency and the start shown — and the booking charges
-- exactly that (D32 consequence 3, D115: "the charge is exactly what was quoted"). A discount the
-- seller edits after this row exists reaches the NEXT checkout, never this one (FR-010).
--
-- `amount_minor`, `fee_minor` and `charged_minor` hold the quote's price, buyer fee and total, as
-- on every other kind, so every reader of those columns reads a purchase unchanged.

ALTER TABLE checkout_intent DROP CONSTRAINT IF EXISTS checkout_intent_kind_check;
ALTER TABLE checkout_intent ADD CONSTRAINT checkout_intent_kind_check
    CHECK (kind IN ('bid', 'claim', 'activation', 'purchase'));

ALTER TABLE checkout_intent ADD COLUMN IF NOT EXISTS purchase_quote JSONB;

DO $$
BEGIN
    ALTER TABLE checkout_intent ADD CONSTRAINT checkout_intent_purchase_quote
        CHECK ((kind = 'purchase') = (purchase_quote IS NOT NULL));
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;
