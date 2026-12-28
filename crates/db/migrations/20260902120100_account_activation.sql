-- D93: an account is ACTIVATED by its first successful purchase: a bought slot, a paid rank
-- claim, or the Account Activation SKU. Identity state, so it lives on the account; the
-- off-session mandate lives on the rail's own payer record because a mandate is a fact about an
-- instrument on one rail.
--
-- The terms the buyer accepted at that checkout are stamped here too (D81 versions the legal
-- texts; a dispute is judged against the terms live at the time).

ALTER TABLE account ADD COLUMN IF NOT EXISTS activated_at TIMESTAMPTZ;
ALTER TABLE account ADD COLUMN IF NOT EXISTS tos_version TEXT;
ALTER TABLE account ADD COLUMN IF NOT EXISTS tos_accepted_at TIMESTAMPTZ;
