-- Deferred work.
--
-- A job is enqueued in the SAME transaction as the change that requires it, so an auction close
-- scheduled by a bid cannot exist if the bid rolled back — the same rule as the outbox, for the
-- same reason.

CREATE TABLE IF NOT EXISTS ever_now_job (
    id           BIGSERIAL PRIMARY KEY,
    kind         TEXT        NOT NULL,
    payload      JSONB       NOT NULL,
    -- The earliest the job may run. NULL means as soon as a worker is free.
    run_at       TIMESTAMPTZ,
    -- NULL until a worker claims it; set so a crashed worker's jobs can be reclaimed by age.
    claimed_at   TIMESTAMPTZ,
    completed_at TIMESTAMPTZ,
    attempts     INT         NOT NULL DEFAULT 0,
    last_error   TEXT,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- The claim query's index: unclaimed, incomplete, due. Partial so it stays small as completed
-- jobs accumulate — the table grows for ever and the working set does not.
CREATE INDEX IF NOT EXISTS ever_now_job_claimable
    ON ever_now_job (run_at NULLS FIRST, id)
    WHERE claimed_at IS NULL AND completed_at IS NULL;
