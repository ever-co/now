-- SPDX-License-Identifier: Apache-2.0
-- Operator slots and the scheduled start (spec 034 FR-037–FR-043, ruling D120).
--
-- ## Why a listing may stop being a queue
--
-- A sold slot starts at `max(close, queue_until) + lead` (`engine::slot_commitment`): the serial
-- queue of D34/D25, which schedules nothing. An OPERATED profile has people behind it who can start
-- new work only in certain windows, so a listing may choose `start_rule = 'operator_slots'`: then a
-- sale starts at the first instant inside a pushed window with free capacity, and the window is
-- booked. `queue` stays the default and is today's rule, byte for byte.
--
-- The rule is a LISTING attribute the seller sets — never derived from `kind`, `managed_by` or a
-- badge (D50 §1; `tools/check-kind-not-ranked.mjs` covers this plugin).
--
-- ## Capacity, holds, bookings
--
-- A window's `capacity` counts sales that START in it. `booked` is the sales committed there; a
-- live HOLD (a buy-now checkout between intent and payment, or an open auction round displaying its
-- start) reserves one more. booked + held never exceed capacity: a CHECK says so, and every
-- writer moves those counts with one guarded UPDATE of the window row. A hold is converted to
-- `booked` by the sale it was for, and released when its intent expires, its round lapses, or the
-- sale is cancelled before start.

ALTER TABLE p_auction.listing
    ADD COLUMN IF NOT EXISTS start_rule TEXT NOT NULL DEFAULT 'queue';
DO $$
BEGIN
    ALTER TABLE p_auction.listing ADD CONSTRAINT listing_start_rule
        CHECK (start_rule IN ('queue', 'operator_slots'));
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

CREATE TABLE IF NOT EXISTS p_auction.operator_slot (
    seller     TEXT        NOT NULL REFERENCES p_auction.listing (seller),
    start_at   TIMESTAMPTZ NOT NULL,
    end_at     TIMESTAMPTZ NOT NULL,
    capacity   INT         NOT NULL CHECK (capacity > 0),
    booked     INT         NOT NULL DEFAULT 0 CHECK (booked >= 0),
    -- Live holds, counted ON the window row: a hold is taken by a guarded UPDATE of this row, so
    -- two concurrent holders serialise on it and can never both take the last unit.
    held       INT         NOT NULL DEFAULT 0 CHECK (held >= 0),
    -- What the seller last pushed. A push may remove or shrink a window that is booked or held;
    -- it is then kept at what it holds (`capacity`), and as each unit comes back the capacity
    -- settles toward this — so a withdrawn window never becomes sellable again. 0 = withdrawn.
    pushed_capacity INT    NOT NULL CHECK (pushed_capacity >= 0),
    source     TEXT        NOT NULL CHECK (source IN ('workspace_api', 'console')),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (seller, start_at),
    CHECK (end_at > start_at),
    CHECK (booked + held <= capacity)
);

CREATE TABLE IF NOT EXISTS p_auction.operator_hold (
    id           TEXT        PRIMARY KEY,                    -- ULID
    seller       TEXT        NOT NULL,
    -- The window's start: windows are replaced by a push, so a hold names its window by value
    -- rather than by a foreign key a replacement would have to work around.
    start_at     TIMESTAMPTZ NOT NULL,
    holder_kind  TEXT        NOT NULL CHECK (holder_kind IN ('checkout', 'round', 'slot')),
    holder_id    TEXT        NOT NULL,
    state        TEXT        NOT NULL CHECK (state IN ('held', 'booked', 'released')),
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    settled_at   TIMESTAMPTZ
);

-- One live hold per holder: a retried checkout or a re-run close finds its own, never a second.
CREATE UNIQUE INDEX IF NOT EXISTS operator_hold_live_holder
    ON p_auction.operator_hold (holder_kind, holder_id) WHERE state = 'held';
CREATE INDEX IF NOT EXISTS operator_hold_window
    ON p_auction.operator_hold (seller, start_at) WHERE state = 'held';
