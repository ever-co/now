-- The checkout: the action-layer record of "somebody is paying for X" (D83,
-- payment-creates-the-account).
--
-- Core rather than a plugin schema, and rail-neutral by construction (D30): one row names an
-- auction bid, a rank claim OR an account activation, and plugins may not know each other. What
-- the rail calls the payment is an opaque string here (`rail_ref`), never parsed.
--
-- Nothing a browser says moves this row. Only a verified notification from the rail, the sweep's
-- own read-back at the rail, or the worker's rail call changes `state` — which is why the row
-- carries a `public_token` a browser must present merely to READ it.

CREATE TABLE IF NOT EXISTS checkout_intent (
    id                  TEXT        PRIMARY KEY,                 -- ULID
    -- 256-bit hex a browser must present to read the row. Without it the id space could be
    -- probed for other people's purchases; with it a checkout is readable only by the tab that
    -- opened it (and whatever that tab handed the token to).
    public_token        TEXT        NOT NULL UNIQUE,
    kind                TEXT        NOT NULL CHECK (kind IN ('bid', 'claim', 'activation')),
    surface             TEXT        NOT NULL DEFAULT 'element'
                                    CHECK (surface IN ('element', 'hosted')),
    -- pending      : prepared; the buyer has not completed it
    -- superseding  : the hosted fallback is replacing the element payment (short-lived)
    -- booked       : the purchase is on the books (terminal for the checkout)
    -- refused      : the engine said no after the payer paid (hold lane: voiding follows)
    -- voiding/voided     : a refused or abandoned hold being / been released at the rail
    -- refunding/refunded : a refused captured payment being / been returned in full
    -- expired/canceled   : the rail or the sweep closed it; nothing was charged
    state               TEXT        NOT NULL DEFAULT 'pending'
                                    CHECK (state IN ('pending', 'superseding', 'booked',
                                                     'refused', 'voiding', 'voided',
                                                     'refunding', 'refunded',
                                                     'expired', 'canceled')),
    -- Who. NULL until the notification mints the account (a signed-out checkout), or set from
    -- the session at preparation (a signed-in one).
    account_id          TEXT        REFERENCES account (id),
    -- Collected at checkout. THE authority for the minted account's address:
    -- a contact the rail reports is compared against it, never substituted for it.
    buyer_email         TEXT        NOT NULL,
    -- The bid's seller (a handle).
    seller              TEXT,
    -- The claim's board.
    tag                 TEXT,
    market              TEXT,
    locale              TEXT        NOT NULL DEFAULT '',
    -- A signed-out claim names the handle the seller-to-be wants; checked twice, never reserved.
    handle              TEXT,
    -- Money, amount and currency always together (D72 2.4).
    amount_minor        BIGINT      NOT NULL CHECK (amount_minor >= 0),
    fee_minor           BIGINT      NOT NULL CHECK (fee_minor >= 0),
    charged_minor       BIGINT      NOT NULL CHECK (charged_minor >= 0),
    currency            TEXT        NOT NULL,
    -- hold: authorise now, capture at win. capture: charge now, refund if displaced (D1).
    lane                TEXT        NOT NULL CHECK (lane IN ('hold', 'capture')),
    -- Stored, never inferred (D66).
    platform_entity     TEXT        NOT NULL,
    rail                TEXT        NOT NULL,
    -- test | live: so a test-mode row can never be mistaken for real money in a report (D81).
    rail_mode           TEXT        NOT NULL CHECK (rail_mode IN ('test', 'live')),
    -- The payment as the rail knows it (element surface), or the hosted page (hosted surface).
    rail_ref            TEXT,
    -- The rail's payer object, opaque.
    rail_payer          TEXT,
    -- What the browser needs to complete the payment; replayed on a retried preparation.
    -- Never logged, readable only with the public token.
    browser_credential  TEXT,
    -- The request's identity (FR-4): a replay returns the stored answer; a different request
    -- under the same key is refused.
    idempotency_key     TEXT        NOT NULL UNIQUE,
    request_fingerprint TEXT        NOT NULL,
    -- Which legal texts the page displayed (D81); the acceptance is stamped at booking.
    tos_version         TEXT        NOT NULL,
    privacy_version     TEXT        NOT NULL,
    disclosures_version TEXT        NOT NULL,
    accepted_at         TIMESTAMPTZ,
    -- Where the checkout came from, for the per-address and per-origin limits on preparation.
    client_ip           TEXT,
    -- Outcome.
    domain_ref          TEXT,                                    -- auction id / slot id / account
    refusal_reason      TEXT,
    last_failure        TEXT,
    -- The movement key of the refund a refused captured payment is being returned through; the
    -- worker flips refunding -> refunded when the rail confirms THAT refund settled, never from a
    -- delivery alone (the ledger fact comes first).
    refund_movement     TEXT,
    account_created     BOOLEAN     NOT NULL DEFAULT FALSE,
    signin_link_sent    BOOLEAN     NOT NULL DEFAULT FALSE,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    authorized_at       TIMESTAMPTZ,
    booked_at           TIMESTAMPTZ,
    closed_at           TIMESTAMPTZ,
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- A notification names the rail's object and nothing else; this is the way back to the row.
CREATE INDEX IF NOT EXISTS checkout_intent_rail_ref ON checkout_intent (rail, rail_ref);
-- The sweep's working set: what is still open.
CREATE INDEX IF NOT EXISTS checkout_intent_open
    ON checkout_intent (created_at) WHERE state IN ('pending', 'superseding');
-- The per-address preparation limit counts over a window.
CREATE INDEX IF NOT EXISTS checkout_intent_by_email ON checkout_intent (buyer_email, created_at);
CREATE INDEX IF NOT EXISTS checkout_intent_by_ip ON checkout_intent (client_ip, created_at)
    WHERE client_ip IS NOT NULL;
