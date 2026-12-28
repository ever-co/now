-- SPDX-License-Identifier: Apache-2.0
-- The Ever Pay rail's own schema (D70: a plugin owns its schema, applied by the composition root).
--
-- Ever Pay is the system of record for every party, flow and charge: a payer is found there by
-- `external_id` = the Ever Now account id. What lives here is what the checkout's storage half must read
-- INSIDE a transaction (no network call may happen there), and what Ever Pay does not tell an
-- integrator back: which hold a capture consumed, and how much of each charge Ever Now already refunded.

CREATE SCHEMA IF NOT EXISTS p_payments_ever_pay;

-- An Ever Now account's party at Ever Pay, as last seen. One row per role: the same person can buy
-- (`pyr_…`) and sell (`pye_…`).
CREATE TABLE IF NOT EXISTS p_payments_ever_pay.party (
    entity              TEXT        NOT NULL,
    role                TEXT        NOT NULL CHECK (role IN ('payer', 'payee')),
    account_id          TEXT        NOT NULL,
    party_id            TEXT        NOT NULL,
    -- Payee standing, as Ever Pay last stated it (`GET /v1/payees/{id}/standing`).
    can_receive         BOOLEAN     NOT NULL DEFAULT FALSE,
    onboarding_complete BOOLEAN     NOT NULL DEFAULT FALSE,
    blocked_reason      TEXT,
    outstanding         TEXT[]      NOT NULL DEFAULT '{}',
    last_read_at        TIMESTAMPTZ,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (entity, role, account_id),
    UNIQUE (entity, role, party_id)
);

-- A signed-out buyer's payer, known only by the normalised address they typed at checkout. The
-- account minted by the booking is attached to the same payer (`party`), never a second one.
CREATE TABLE IF NOT EXISTS p_payments_ever_pay.pending_payer (
    entity     TEXT        NOT NULL,
    email      TEXT        NOT NULL,
    party_id   TEXT        NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (entity, email)
);

-- What this rail handed back as a hold or a capture reference.
--
-- `hold`: a bid's commitment (`hold_…`). On the direct pipe nothing can be authorized before the
-- slot exists — the authorization is made on the SELLER's account, for the slot's block, when the
-- flow starts — so a hold records that the payer has a usable saved method (and, when one was
-- adopted, the Ever Pay reservation behind it).
-- `flow`: the Ever Pay flow a sale opened (`flow_…`), the reference refunds name.
CREATE TABLE IF NOT EXISTS p_payments_ever_pay.movement (
    id              TEXT        PRIMARY KEY,
    kind            TEXT        NOT NULL CHECK (kind IN ('hold', 'flow')),
    entity          TEXT        NOT NULL,
    idempotency_key TEXT        NOT NULL UNIQUE,
    payer_account   TEXT        NOT NULL,
    payer_party     TEXT        NOT NULL,
    payee_party     TEXT,
    amount_minor    BIGINT      NOT NULL CHECK (amount_minor >= 0),
    currency        TEXT        NOT NULL,
    reservation     TEXT,
    slot_id         TEXT,
    -- The hold a flow consumed, so a release that arrives after the capture can see it was used.
    hold_id         TEXT,
    status          TEXT        NOT NULL CHECK (status IN ('held', 'released', 'captured', 'open', 'closed')),
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS movement_slot ON p_payments_ever_pay.movement (slot_id) WHERE slot_id IS NOT NULL;

-- Refunds made against a flow's charges. Ever Pay's charge object does not state how much of it is
-- already refunded, so the remainder a second partial refund may take is computed from here.
CREATE TABLE IF NOT EXISTS p_payments_ever_pay.refund (
    idempotency_key TEXT        NOT NULL,
    charge_id       TEXT        NOT NULL,
    flow_id         TEXT        NOT NULL,
    refund_id       TEXT        NOT NULL,
    amount_minor    BIGINT      NOT NULL CHECK (amount_minor > 0),
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (idempotency_key, charge_id)
);

CREATE INDEX IF NOT EXISTS refund_charge ON p_payments_ever_pay.refund (charge_id);

-- Delivery replay guard (same lease shape as the Stripe rail's): the raw body is not kept.
CREATE TABLE IF NOT EXISTS p_payments_ever_pay.delivery (
    id             TEXT        PRIMARY KEY,                  -- evt_…
    entity         TEXT        NOT NULL,
    audience       TEXT        NOT NULL CHECK (audience IN ('platform', 'payees')),
    type           TEXT        NOT NULL,
    object_id      TEXT,
    payload_digest TEXT        NOT NULL,
    received_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    claimed_at     TIMESTAMPTZ,
    processed_at   TIMESTAMPTZ,
    outcome        TEXT,
    attempts       INT         NOT NULL DEFAULT 0
);

-- An Ever Pay hosted session (`cs_…`: save a card, connect an account) and the checkout it serves.
CREATE TABLE IF NOT EXISTS p_payments_ever_pay.hosted (
    session      TEXT        PRIMARY KEY,
    entity       TEXT        NOT NULL,
    kind         TEXT        NOT NULL CHECK (kind IN ('save_method', 'connect')),
    party_id     TEXT        NOT NULL,
    -- What the checkout prepared it for: a saved card carries no amount at Ever Pay, and the
    -- booking checks what it books against what the buyer was shown.
    amount_minor BIGINT,
    currency     TEXT,
    checkout_id  TEXT,
    payment      TEXT,
    completed_at TIMESTAMPTZ,
    -- Set when the checkout abandoned it: the session holds no money, so voiding it is local.
    voided_at    TIMESTAMPTZ,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS hosted_party ON p_payments_ever_pay.hosted (party_id);
