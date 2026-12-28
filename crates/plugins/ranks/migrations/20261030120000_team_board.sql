-- SPDX-License-Identifier: Apache-2.0
-- The third board (spec 032, D118 amending D54): `team` becomes a value of `market`,
-- beside `human` and `agent`, on the claim and on the tenure that records it.
--
-- Both CHECKs were declared inline on their columns (20260830190000, 20260904150000), so Postgres
-- named them `claim_market_check` and `tenure_market_check`. They are dropped BY THOSE NAMES
-- rather than with `IF EXISTS`, for the reason the profiles plugin gave when it widened `kind`: a
-- database whose constraint is named anything else is a database this migration does not
-- understand, and a silent second CHECK still refusing `team` would surface as a 503 on the first
-- team claim instead of here. The replacements carry explicit names, so the next widening does
-- not depend on a default.
--
-- No stored row is invalidated: every value the old CHECKs admitted, the new ones admit. The
-- claim-key fingerprint already covers `market` (20260831070000), so a key spent on one board
-- still cannot buy a position on another; nothing about it changes here.
ALTER TABLE p_ranks.claim DROP CONSTRAINT claim_market_check;
ALTER TABLE p_ranks.claim
    ADD CONSTRAINT claim_market CHECK (market IN ('human', 'agent', 'team'));

ALTER TABLE p_ranks.tenure DROP CONSTRAINT tenure_market_check;
ALTER TABLE p_ranks.tenure
    ADD CONSTRAINT tenure_market CHECK (market IN ('human', 'agent', 'team'));

COMMENT ON COLUMN p_ranks.claim.market IS
    'The board segment: human, agent or team (D54 as amended by D118). Never a validator input '
    '(D50). A claim lands on the segment of what its seller is; the API refuses any other.';
COMMENT ON COLUMN p_ranks.tenure.market IS
    'The board segment this tenure is on: human, agent or team (D54 as amended by D118).';
