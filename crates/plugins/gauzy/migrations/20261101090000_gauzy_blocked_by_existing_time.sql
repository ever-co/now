-- SPDX-License-Identifier: Apache-2.0
-- A record Gauzy already holds other time for.
--
-- Gauzy's manual create deletes ANY time of the employee it overlaps — a desktop timer's, a
-- person's, another integration's — not only this connector's. So before a create or a move the
-- writer lists the employee's logs over the day, and a slot whose window lands on time this
-- connection did not write is not written: it waits here, with a sentence saying which time is in
-- the way, until the seller moves that time or maps the worker to another employee (a mapping, or
-- "retry", sends it back to the writer).
--
-- The state list is replaced whole, under the constraint's own name, so the rule stays one named
-- constraint rather than two that must be read together.

ALTER TABLE p_gauzy.record DROP CONSTRAINT IF EXISTS gauzy_record_state;
ALTER TABLE p_gauzy.record ADD CONSTRAINT gauzy_record_state
    CHECK (state IN ('pending', 'written', 'needs_mapping', 'parked', 'corrected_to_zero',
                     'blocked_by_existing_time'));
