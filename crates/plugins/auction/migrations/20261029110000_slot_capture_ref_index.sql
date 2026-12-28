-- SPDX-License-Identifier: Apache-2.0
-- The seller workspace's sales read-back joins a sale to the event that announced it by the
-- sale's capture reference (spec 034 FR-044), and refunds and transfers look a sale up by it too.
-- An index, not a constraint: the column predates the read-back and nothing promises it unique
-- across history.
CREATE INDEX IF NOT EXISTS slot_capture_ref ON p_auction.slot (capture_ref);
