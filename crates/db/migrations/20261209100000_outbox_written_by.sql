-- SPDX-License-Identifier: Apache-2.0
-- Which transaction wrote each event.
--
-- An event's id is minted when the event is written and the event is visible when its transaction
-- commits, so ids become visible out of order: one written first can commit last. A reader that
-- remembers only the newest id it has seen never looks at it. With the writer recorded, a reader that
-- remembers the snapshot it last read under can ask exactly which events it could not see then
-- (`pg_visible_in_snapshot`).
--
-- NULL on every row written before this. Two statements, so that no row is rewritten: a default given
-- with the column would be computed for each existing one.

ALTER TABLE ever_now_outbox ADD COLUMN IF NOT EXISTS written_by xid8;
ALTER TABLE ever_now_outbox ALTER COLUMN written_by SET DEFAULT pg_current_xact_id();
