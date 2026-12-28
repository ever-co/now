-- SPDX-License-Identifier: Apache-2.0
-- When an opening was last SENT to Ever Pay under its current key.
--
-- A retry may move an opening to a new key only once nothing sent under the old one can still be
-- running at Ever Pay. That window has to be measured from the last send that could have run, not
-- from when the key was first used: a same-key resend with a new body keeps the key's age, so a
-- request sent at 105 s and still running would otherwise be "older than the window" at 225 s and
-- a second flow could open beside it. NULL: nothing has been sent under the current key.
ALTER TABLE p_payments_ever_pay.opening ADD COLUMN IF NOT EXISTS last_sent_at TIMESTAMPTZ;
