-- A rank claim's idempotency key records WHAT was asked, not merely that it was spent.
--
-- THE DEFECT THIS CLOSES
--
-- `place_claim` selected `response` by key and returned it before seller, tag, locale, market or
-- amount had been compared. So a seller who reused a key to pay MORE and climb was answered
-- "claimed" — with the earlier claim's `amount_minor` and `total_today_minor` — and did not move.
-- The board is public and sorted by what was paid, and its one disclosure is *rank is what you
-- pay*. This contradicted it in the only direction nobody outside can audit: the row says the old
-- number because the new money never moved.
--
-- The other four fields are the board position itself. A key reused across tags, locales or
-- markets bought a position on a board it never touched, and the response named that board.
--
-- WHY THE LEDGER'S OWN FINGERPRINT COULD NOT CATCH IT
--
-- `ledger_idempotency` compares a fingerprint of the MONEY before reusing an entry under a claimed
-- reference. That guard is real and stays — but the replay is answered in the domain layer with
-- empty effects, so the host applies nothing and the ledger is never reached. One guard asks "is
-- this the same request?"; the other asks "is this the same movement?". A request that never
-- becomes a movement is only ever seen by the first.
--
-- THERE IS NO NULL, AND THAT IS THE DECISION
--
-- Keys claimed before this column existed have no fingerprint. Reading that as "cannot compare, so
-- accept" would leave every one of them permanently unguarded — the hole above, kept open forever
-- for the oldest keys. So the column is NOT NULL from its first moment, existing rows are
-- backfilled with a sentinel no computed fingerprint can equal (version `v0` is never minted), and
-- such a key is REFUSED with a message that says why rather than blaming the caller.
--
-- The cost is that a genuine retry of a pre-migration claim gets an error instead of its original
-- answer. Pre-launch there is no real traffic, so that cost is zero today — and it is the safe
-- direction regardless: a refusal is visible and recoverable under a new key, while a wrongly
-- granted success is invisible and leaves a public board asserting a payment that never happened.
--
-- WHAT THE FINGERPRINT COVERS: seller, tag, locale, market, DAY, amount and currency. The day is
-- in it because `day` is part of `p_ranks.claim`'s primary key — tomorrow's claim on the same
-- board at the same price is a different purchase, and a client keying off (seller, tag) for a
-- standing daily buy would otherwise spend that key once and be told `claimed` every day after
-- while buying nothing. Excluding it to keep a midnight-crossing retry replayable would trade a
-- seconds-wide window for a permanent silent no-op.
--
ALTER TABLE p_ranks.claim_key
    ADD COLUMN IF NOT EXISTS request_fingerprint TEXT NOT NULL
        DEFAULT 'v0:claimed-before-fingerprints';

-- The DEFAULT deliberately STAYS. Dropping it is the tidier end state and it breaks a rolling
-- deploy: migrations run as their own step (`ever-now-cli migrate`), so during a rollout the old pods are
-- still serving and their INSERT names no fingerprint column. Without a default that INSERT hits
-- NOT NULL and every bid and rank claim fails on the money path for the length of the rollout.
-- Expand now, contract when the old code is gone — the sentinel's own unreplayability is what
-- makes a row written by an old pod safe in the meantime.

COMMENT ON COLUMN p_ranks.claim_key.request_fingerprint IS
    'Canonical versioned fingerprint of the claim this key was spent on (ever_now_core::idempotency): '
    'domain, seller, tag, locale, market, amount and currency — the board position and its price. '
    'Compared before the stored response is returned; a mismatch is a refusal, not a replay. The '
    'sentinel v0:claimed-before-fingerprints marks a key claimed before this column existed.';
