-- Notification fan-out (D13, plugin-owned per D70).
--
-- One row per outbox event this plugin has HANDLED — the same dedupe discipline as the realtime
-- dispatcher's `dispatched_at`, kept in this plugin's own schema because a second consumer must
-- never share the first one's marker: "the page saw it" and "the person was told" are different
-- facts with different owners.

CREATE SCHEMA IF NOT EXISTS p_notify;

CREATE TABLE p_notify.done (
    outbox_id TEXT PRIMARY KEY,
    done_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Notifications start from NOW: everything already in the outbox predates this plugin, and a
-- fresh deploy that suddenly mails months of history would be a bug wearing a backfill's face.
INSERT INTO p_notify.done (outbox_id)
SELECT id FROM ever_now_outbox
ON CONFLICT DO NOTHING;
