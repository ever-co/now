-- The Stripe plugin's own schema (D70): what THIS rail knows about Ever Now's accounts.
--
-- Everything Stripe-shaped lives here and nowhere else. The core stores opaque references; this
-- schema is where `cus_`, `pm_`, `acct_`, `cs_` and `evt_` identifiers are allowed to mean
-- something. Referencing `account(id)` from a plugin schema is D71's named exception (the plugin
-- API may reach core identity), and it is deliberate: an instrument mapped to an account that does
-- not exist is a movement nobody owns.

CREATE SCHEMA IF NOT EXISTS p_payments_stripe;

-- Replay guard for deliveries. One row per Stripe event id, written BEFORE any effect.
--
-- `claimed_at` is a short lease: the handler's read-back at the rail happens with no transaction
-- open, so a redelivery arriving mid-flight would otherwise find `processed_at IS NULL` and run
-- the same event twice. The lease answers "in flight, try later" until it expires or the first
-- handler finishes; the checkout row lock in the handler's second transaction is the guard that
-- makes the outcome safe even if both ran.
CREATE TABLE IF NOT EXISTS p_payments_stripe.event (
    id              TEXT        PRIMARY KEY,                  -- evt_…
    entity          TEXT        NOT NULL,
    audience        TEXT        NOT NULL CHECK (audience IN ('platform', 'payees')),
    type            TEXT        NOT NULL,
    object_id       TEXT,                                     -- pi_… / re_… / acct_… / cs_…
    -- sha256 of the raw bytes; the raw body is NOT kept (spec 010).
    payload_digest  TEXT        NOT NULL,
    received_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    claimed_at      TIMESTAMPTZ,
    processed_at    TIMESTAMPTZ,
    outcome         TEXT,
    attempts        INT         NOT NULL DEFAULT 0
);

-- Payer mapping: Ever Now account → this entity's Stripe customer. Replaces `payers` in config.
CREATE TABLE IF NOT EXISTS p_payments_stripe.customer (
    entity                 TEXT        NOT NULL,
    account_id             TEXT        NOT NULL REFERENCES account (id),
    customer               TEXT        NOT NULL,              -- cus_…
    default_payment_method TEXT,                              -- pm_…
    -- D93: the off-session consent, captured at the first purchase (the payment carried
    -- `setup_future_usage=off_session` and the buyer accepted the terms).
    mandate_accepted_at    TIMESTAMPTZ,
    created_at             TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at             TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (entity, account_id),
    UNIQUE (entity, customer)
);

-- A customer created for an address that has no account YET (a signed-out checkout). Reused by
-- every later checkout for the same address, and adopted by the account row when the account is
-- minted — so N checkouts do not become N customers, and the instrument the mandate points at is
-- attached to the customer the account actually maps to.
CREATE TABLE IF NOT EXISTS p_payments_stripe.customer_pending (
    entity      TEXT        NOT NULL,
    email       TEXT        NOT NULL,                         -- normalised: trimmed, lower-cased
    customer    TEXT        NOT NULL,                         -- cus_…
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (entity, email)
);

CREATE TABLE IF NOT EXISTS p_payments_stripe.instrument (
    entity          TEXT        NOT NULL,
    account_id      TEXT        NOT NULL REFERENCES account (id),
    payment_method  TEXT        NOT NULL,                     -- pm_…
    customer        TEXT        NOT NULL,                     -- cus_…
    brand           TEXT,
    last4           TEXT,
    exp_month       INT,
    exp_year        INT,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (entity, payment_method)
);

-- Payee mapping: Ever Now account → this entity's Express account. Replaces `payees` in config (D77).
-- The standing columns are what the rail last said, in the contract's neutral words.
CREATE TABLE IF NOT EXISTS p_payments_stripe.payee (
    entity              TEXT        NOT NULL,
    account_id          TEXT        NOT NULL REFERENCES account (id),
    connected_account   TEXT        NOT NULL,                 -- acct_…
    can_receive         BOOLEAN     NOT NULL DEFAULT FALSE,
    onboarding_complete BOOLEAN     NOT NULL DEFAULT FALSE,
    blocked_reason      TEXT,
    outstanding         JSONB       NOT NULL DEFAULT '[]'::jsonb,
    last_read_at        TIMESTAMPTZ,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (entity, account_id),
    UNIQUE (entity, connected_account)
);

-- Hosted fallback: which Checkout Session belongs to which checkout, and which payment it made.
CREATE TABLE IF NOT EXISTS p_payments_stripe.hosted_session (
    session         TEXT        PRIMARY KEY,                  -- cs_…
    checkout_id     TEXT        NOT NULL REFERENCES checkout_intent (id),
    payment_intent  TEXT,                                     -- learnt on completion
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    completed_at    TIMESTAMPTZ
);
