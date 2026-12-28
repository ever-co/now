-- SPDX-License-Identifier: Apache-2.0
-- The waiting `slot.started` / `slot.ended` jobs of one sale, found by its capture (spec 033).
--
-- When a sale's capture succeeds, the rail dispatcher makes that sale's block start and end jobs
-- due at once (`ever_now_worker::rail::PULL_BLOCK_JOBS_FORWARD`), in the transaction that records
-- the capture. Without an index that UPDATE read every unfinished job in the queue — every future
-- close, release, transfer and block job of every sale — on every capture. Partial on exactly the
-- predicate the UPDATE states, so the planner can prove it applies and the index holds only the
-- block jobs still to run.
CREATE INDEX IF NOT EXISTS ever_now_job_block_capture
    ON ever_now_job ((payload->>'capture_ref'))
    WHERE kind IN ('slot.started', 'slot.ended') AND completed_at IS NULL AND parked_at IS NULL;
