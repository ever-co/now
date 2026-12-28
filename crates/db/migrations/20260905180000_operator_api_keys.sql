-- Operator-issued, capped API keys — the credential an AGENT acts under (D4, D96 §2).
--
-- ## The asymmetry this table exists to restore
--
-- Until now the only credential anything could hold on Ever Now was a magic-link SESSION token, and a
-- session is the WIDEST authority the product has: it edits the profile, flips the seller kind,
-- resets the floor, buys rank, places bids and starts payout onboarding. So an operator who wanted
-- an agent to bid on their behalf had exactly one thing to hand it — the key that can also change
-- where their money goes. Doc 07 §2.5 calls the opposite arrangement "the design's most important
-- safety asymmetry": spend-control changes, payout destinations and key management live in the web
-- console, and **a key must never be able to widen itself**.
--
-- A key row is therefore narrower than a session by construction, and the narrowing lives in code
-- (`ever_now_api::auth::Credential`), not in a column somebody could set: there is no `scopes`
-- column here to get wrong, because every key has exactly the same shape and the widening routes
-- refuse a key outright.
--
-- ## Why both caps are NOT NULL with NO DEFAULT
--
-- D96 §2 is explicit and it is a schema-level requirement, not a form-level one: "Agent
-- credentials are not issued until the Operator explicitly sets a per-Bid maximum and a per-day
-- maximum... The form may suggest values; it may not pre-fill them into a submittable state."
--
-- A DEFAULT here would be exactly the "default wearing a costume" the ruling names — every path
-- that forgot to pass a cap would mint a key with one anyway, and the operator would never have
-- decided anything. NOT NULL with no default means the caps travel with the INSERT or the INSERT
-- fails, so no form, no bootstrap and no future migration can smuggle a guessed number past it.
--
-- ## Why the caps carry a currency
--
-- D72: money on the wire is integer minor units WITH its currency, and Ever Now converts nothing. A
-- cap of `50_000` is not a limit until you know whether it is dollars or yen. A key's caps are
-- denominated in one currency and a spend in another is refused rather than converted — refusing
-- is the honest failure, and a conversion nobody ruled on would be an invented exchange rate
-- sitting between an operator's stated limit and their agent's spending.
--
-- ## Revoke by column, never DELETE
--
-- The same convention `account_scope` documents beside it. A revoked key that vanished would take
-- its spend history with it, and the spend history is what an operator reads to find out what
-- their agent did before they turned it off.

CREATE TABLE IF NOT EXISTS api_key (
    id                       TEXT        PRIMARY KEY,
    account_id               TEXT        NOT NULL REFERENCES account (id),
    -- The operator's own name for it ("atlas-prod"), so a list of keys is readable.
    name                     TEXT        NOT NULL,
    -- SHA-256 of the raw key, exactly like `session` and `login_token`. The raw value leaves the
    -- process once, at issuance, and is never recoverable — D12's discipline, unchanged.
    token_hash               TEXT        NOT NULL UNIQUE,
    -- The first characters of the raw key, stored in the clear so the console can show WHICH key a
    -- row is without holding the key. Not a credential: it is far too short to guess the rest from.
    prefix                   TEXT        NOT NULL,
    per_bid_max_minor        BIGINT      NOT NULL CHECK (per_bid_max_minor > 0),
    per_day_max_minor        BIGINT      NOT NULL CHECK (per_day_max_minor > 0),
    -- D4's optional third control: "require human approval above $X". Nullable because it is
    -- genuinely optional, unlike the two above.
    approval_threshold_minor BIGINT      CHECK (approval_threshold_minor IS NULL
                                                OR approval_threshold_minor > 0),
    currency                 TEXT        NOT NULL,
    created_at               TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_used_at             TIMESTAMPTZ,
    revoked_at               TIMESTAMPTZ,
    -- A per-day cap below the per-bid cap is not a stricter key, it is an incoherent one: the
    -- first spend that the per-bid cap admits would already breach the day. Refused here rather
    -- than in the form, because the form is not the only writer.
    CONSTRAINT api_key_day_covers_bid CHECK (per_day_max_minor >= per_bid_max_minor)
);

CREATE INDEX IF NOT EXISTS api_key_account_live_idx
    ON api_key (account_id, created_at DESC)
    WHERE revoked_at IS NULL;

-- What one key has spent, so the rolling per-day cap has something to count.
--
-- ## Why this is its own table rather than a sum over the bid and claim rows
--
-- The obvious cheaper design is to count what the money lanes already write. It does not work:
-- those rows record the ACCOUNT that spent (`bidder`, the claim's seller), never the credential.
-- Two keys on one account would then share one budget, and an operator who gave their research
-- agent $20/day and their booking agent $200/day would have given both $220 — which is not what
-- either number said. A cap that cannot be attributed to the key it was set on is not a cap.
--
-- ## Why a spend is recorded when the request is ACCEPTED, not when the money settles
--
-- Under a payment rail a purchase is prepared now and captured later by the webhook, so a cap that
-- only counted settlements would let a key prepare a hundred checkouts inside one day and breach
-- its limit a hundred times over before the first one settled. The honest cost of counting at
-- acceptance is that an abandoned checkout still consumes the day's budget; that is the
-- conservative direction, and it is the direction an operator setting a spending limit is asking
-- for.
CREATE TABLE IF NOT EXISTS api_key_spend (
    id           TEXT        PRIMARY KEY,
    api_key_id   TEXT        NOT NULL REFERENCES api_key (id),
    amount_minor BIGINT      NOT NULL CHECK (amount_minor > 0),
    currency     TEXT        NOT NULL,
    -- `bid`, `claim` or `checkout` — which lane admitted it, so a reading is explicable.
    lane         TEXT        NOT NULL,
    -- The lane's own reference (an idempotency key, a checkout id): what ties a row here back to
    -- the purchase it counted, for anyone reconciling the two.
    reference    TEXT,
    occurred_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- The rolling-window read is always "this key, since this instant", so the index leads with the
-- key and orders by time.
CREATE INDEX IF NOT EXISTS api_key_spend_window_idx
    ON api_key_spend (api_key_id, occurred_at DESC);
