-- D115's fee schedule, as configuration rows the core reads (D32 consequence 1).
--
-- One row per (side, currency, effective_from). The host reads the latest row in force for each
-- side at boot (`ever_now_plugin_host::fees::load_fee_schedule`), and every fee the money path
-- computes comes from what it read: the buyer fee quoted at checkout, the bounds settlement checks
-- it against, and the seller fee fixed at settlement. A changed rate is a new row with a later
-- `effective_from`, never an UPDATE: a schedule that was in force is history the ledger's entries
-- were priced under, and it stays readable.
--
-- `ruling` names the ruling a row carries, so a reader of the table can find why.
CREATE TABLE IF NOT EXISTS fee_schedule (
    side            TEXT        NOT NULL CHECK (side IN ('buyer', 'seller')),
    currency        TEXT        NOT NULL,
    effective_from  TIMESTAMPTZ NOT NULL,
    threshold_minor BIGINT      NOT NULL CHECK (threshold_minor >= 0),
    starter_bps     BIGINT      NOT NULL CHECK (starter_bps BETWEEN 0 AND 10000),
    pro_bps         BIGINT      NOT NULL CHECK (pro_bps BETWEEN 0 AND 10000),
    ruling          TEXT        NOT NULL,
    PRIMARY KEY (side, currency, effective_from)
);

-- D115, effective on deploy: buyers 5% on the first $1,000 a calendar month then 3%;
-- sellers 10% on the first $1,000 of counted sales then 5%. `-infinity` because "on deploy" has no
-- date a migration can know, and no earlier row exists for it to supersede.
INSERT INTO fee_schedule (side, currency, effective_from, threshold_minor, starter_bps, pro_bps, ruling)
VALUES
    ('buyer',  'USD', '-infinity', 100000,  500, 300, 'D115'),
    ('seller', 'USD', '-infinity', 100000, 1000, 500, 'D115')
ON CONFLICT DO NOTHING;

-- The buyer fee is quoted once and frozen on the checkout (FR-004): the fee itself is `fee_minor`,
-- already there. These record WHY it was that figure: the buyer's volume already counted that
-- month when it was quoted, and which month. Nullable, because a checkout prepared before D115
-- was priced at a flat rate with no basis at all.
ALTER TABLE checkout_intent
    ADD COLUMN IF NOT EXISTS fee_basis_minor BIGINT CHECK (fee_basis_minor IS NULL OR fee_basis_minor >= 0),
    ADD COLUMN IF NOT EXISTS fee_month       DATE;
