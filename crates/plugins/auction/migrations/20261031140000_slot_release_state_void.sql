-- SPDX-License-Identifier: Apache-2.0
-- `void`: the release gate of a block nobody paid for (spec 033).
--
-- A sale is written before its money moves. If the capture is then declined, or fails for good, a
-- slot that kept its gate open (`pending` on the escrow lane, `none` otherwise) would let a buyer
-- still confirm it — booking the seller's release-settle for money that never arrived — or
-- refuse or cancel it. `void` is terminal: the block's end job sets it with the cancellation it
-- publishes, the buyer's three actions refuse it with a sentence, and the release and the transfer
-- find nothing to do. It carries no money and no ledger row is ever written for it.
--
-- The CHECK was added inline by `20260830180000_escrow`, so Postgres named it
-- `slot_release_state_check`; it is dropped and added back under that same explicit name with the
-- new value, a superset of the old list, so every stored row still satisfies it.
ALTER TABLE p_auction.slot DROP CONSTRAINT IF EXISTS slot_release_state_check;
ALTER TABLE p_auction.slot ADD CONSTRAINT slot_release_state_check
    CHECK (release_state IN ('none', 'pending', 'released', 'disputed', 'refunded', 'void'));
