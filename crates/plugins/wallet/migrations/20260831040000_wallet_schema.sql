-- Wallet — the seller's view of money the LEDGER holds (D2), plus the D3 trust tier that decides
-- how long a settled batch waits before it may leave.
--
-- What is deliberately ABSENT: a balance. Ever Now holds no stored value (D2) — the wallet is a VIEW
-- computed from `ledger_posting` on every read. A balance column here would be a second source of
-- truth for money, and when two sources of truth for money disagree the cached one is always the
-- one that is wrong.
--
-- No FK to the core account table for `handle`: plugin isolation (D70) — the handle is a foreign
-- identity referenced by value, exactly as `p_profiles` does it and for the same reason.

CREATE SCHEMA IF NOT EXISTS p_wallet;

-- Why `tier` is STORED rather than computed from the current rows on read:
--
--   tier 1 is a Stripe Identity document check — a paid API call whose result is a fact about the
--          world that exists nowhere else in this database;
--   tier 2 is a judgement over history (N clean sales, no disputes, minimum account age — D3),
--          made at a MOMENT by an assessment whose thresholds can themselves change.
--
-- Both are facts somebody established, not properties of the current row set. Recomputing them
-- would silently re-rank every seller each time a threshold moved — including DOWNWARD, taking
-- back a payout speed a seller had already been promised.
--
-- The ABSENCE of a row is tier 0: a seller nobody has assessed is a new seller, which is exactly
-- D3's baseline. Reading that must never require a write.
CREATE TABLE p_wallet.seller (
    handle         TEXT PRIMARY KEY,
    tier           SMALLINT NOT NULL DEFAULT 0 CHECK (tier BETWEEN 0 AND 2),
    -- When the Stripe Identity check passed (D3 tier 1) — the date behind the "ID verified" badge.
    id_verified_at TIMESTAMPTZ,
    -- When the clean-history assessment granted tier 2 (D3).
    proven_at      TIMESTAMPTZ,
    updated_at     TIMESTAMPTZ NOT NULL DEFAULT now()
);
