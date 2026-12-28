-- A bid's idempotency claim records WHAT was asked, not merely that a key was spent.
--
-- THE DEFECT THIS CLOSES
--
-- `service::place_bid` asked `store::claim_bid_key(key)`, which selected `response` and nothing
-- else, and returned it before seller, bidder or amount had been looked at. A caller who reused a
-- key for a DIFFERENT bid was therefore told they had won — handed the first buyer's `slot_id`,
-- the first buyer's amount, and the first buyer's slot times. No slot was sold to them, no bid row
-- was written, no event was published, and not one minor unit moved. The response said otherwise
-- and nothing recorded the discrepancy.
--
-- Idempotency means *this exact request, at most once*. The old guard implemented only the second
-- half of that sentence, which is the half that cannot be violated by an attacker and the half
-- that was never in danger.
--
-- WHY THE LEDGER'S OWN FINGERPRINT COULD NOT CATCH IT
--
-- `ledger_idempotency` compares a fingerprint of the MONEY before reusing an entry under a claimed
-- reference (see crates/db/migrations/20260830120000_ledger_idempotency.sql). That check is real
-- and stays. It simply never runs here: the replay is answered in the domain layer with empty
-- effects, so the host is handed nothing to apply and the ledger is never reached. A money guard
-- is not reached by a request that never becomes money. The two guards are complementary — this
-- one asks "is this the same request?", that one asks "is this the same movement?" — and neither
-- is a substitute for the other.
--
-- THERE IS NO NULL, AND THAT IS THE DECISION
--
-- Rows claimed before this column existed have no fingerprint. Treating that as "cannot compare,
-- so accept" would leave every key claimed up to this migration permanently unguarded — the exact
-- hole above, kept open forever for the oldest keys, which are also the ones an attacker has had
-- the longest to learn. So the column is NOT NULL from its first moment and existing rows are
-- backfilled with a sentinel that no computed fingerprint can ever equal (version `v0` is never
-- minted). Such a key is REFUSED: it can no longer be replayed at all, and the refusal says so
-- rather than pretending the caller changed something.
--
-- The cost of that choice is a genuine retry of a pre-migration purchase getting an error instead
-- of its original answer. Pre-launch there is no real traffic — the only rows are development and
-- test rows — so the cost is zero today, and the direction is the safe one regardless: a refusal
-- is visible and the caller can retry under a new key, whereas a wrongly-granted success is
-- invisible, moves no money, and is discovered by whoever was not paid.
--
-- The DEFAULT deliberately STAYS. Dropping it would make a forgotten INSERT column fail loudly,
-- which reads as the tidier choice until you notice WHERE it fails: migrations run as their own
-- step (`ever-now-cli migrate`), so in a rolling deploy the old pods keep serving with an INSERT that
-- names no fingerprint column. Without a default, every bid and every rank claim from an old pod
-- dies on NOT NULL for the whole rollout window — a money-path outage in exchange for tidiness.
-- Expand now, contract when the old code is gone. A row an old pod writes carries the sentinel,
-- and the sentinel is unreplayable by construction, so it is safe in the meantime.
ALTER TABLE p_auction.bid_claim
    ADD COLUMN IF NOT EXISTS request_fingerprint TEXT NOT NULL
        DEFAULT 'v0:claimed-before-fingerprints';

COMMENT ON COLUMN p_auction.bid_claim.request_fingerprint IS
    'Canonical versioned fingerprint of the bid this key was spent on (ever_now_core::idempotency): '
    'domain, seller, bidder, amount and currency. Compared before the stored response is returned; '
    'a mismatch is a refusal, not a replay. The sentinel v0:claimed-before-fingerprints marks a key '
    'claimed before this column existed, which is unreplayable by construction.';
