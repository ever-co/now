-- SPDX-License-Identifier: Apache-2.0
-- A capture the rail ACCEPTED can still resolve as declined.
--
-- On a rail that takes the money while the time runs — Ever Pay's direct pipe authorizes a slot's
-- block on the seller's account when the slot starts — the capture call is answered when the flow
-- is opened, and a card that refuses at the start is learnt afterwards. The worker resolves that
-- late fact exactly once, through the same terminal-resolution claim refunds use, so the claim may
-- now name it.
ALTER TABLE ever_now_rail_call DROP CONSTRAINT IF EXISTS ever_now_rail_call_resolution_kind;
ALTER TABLE ever_now_rail_call
    ADD CONSTRAINT ever_now_rail_call_resolution_kind
    CHECK (resolution_kind IS NULL
           OR resolution_kind IN ('refund_settled', 'refund_failed', 'capture_failed'));
