-- SPDX-License-Identifier: Apache-2.0
-- Trial applications (spec 040; ruling D124; plugin-owned migrations per D70).
--
-- One row per application. It names the seller by handle and the applicant by account id, by value:
-- no key crosses into another plugin's schema. The composition root says who the seller is and which
-- workspace owns it, and hands both in.
--
-- Everything the applicant wrote is private to the seller and the applicant (FR-007): no public
-- surface reads this table.
CREATE SCHEMA IF NOT EXISTS p_trials;

CREATE TABLE IF NOT EXISTS p_trials.application (
    id                   TEXT        PRIMARY KEY,                       -- ULID
    seller_handle        TEXT        NOT NULL CHECK (seller_handle <> ''),
    workspace_id         TEXT,
    -- Who the "one trial per company" rule counts against: the workspace, or the seller without one.
    provider_key         TEXT        NOT NULL CHECK (provider_key <> ''),
    buyer_account        TEXT        NOT NULL CHECK (buyer_account <> ''),
    work_email           TEXT        NOT NULL CHECK (work_email <> ''),
    -- The registrable domain of the work e-mail, or the whole address at a free mail provider.
    company_key          TEXT        NOT NULL CHECK (company_key <> ''),
    free_mail            BOOLEAN     NOT NULL,
    company              TEXT        CHECK (char_length(company) <= 120),
    website              TEXT        CHECK (char_length(website) <= 300),
    repo_urls            TEXT[]      NOT NULL DEFAULT '{}' CHECK (cardinality(repo_urls) <= 5),
    tools                TEXT[]      NOT NULL DEFAULT '{}' CHECK (cardinality(tools) <= 10),
    what_they_want_to_do TEXT        NOT NULL
                                     CHECK (char_length(what_they_want_to_do) BETWEEN 1 AND 2000),
    requested_members    TEXT[],
    hours                SMALLINT    NOT NULL CHECK (hours BETWEEN 1 AND 4),
    status               TEXT        NOT NULL DEFAULT 'applied'
                                     CHECK (status IN ('applied', 'approved', 'declined', 'expired',
                                                       'paid', 'started', 'ended', 'cancelled')),
    -- The start the applicant was shown, and the one the seller approved.
    proposed_start       TIMESTAMPTZ,
    scheduled_start      TIMESTAMPTZ,
    -- `operator_slot`: the start is a window held for this application. `queue`: the listing starts
    -- what it sells after its queue, so the start is worked out again when the fee is paid.
    start_basis          TEXT        CHECK (start_basis IN ('queue', 'operator_slot')),
    -- Frozen at approval: a later change of the configured fee never reaches an approved application.
    fee_minor            BIGINT      CHECK (fee_minor > 0),
    fee_currency         TEXT        CHECK (char_length(fee_currency) = 3),
    decide_by            TIMESTAMPTZ NOT NULL,
    pay_by               TIMESTAMPTZ,
    decided_by           TEXT        CHECK (decided_by IN ('console', 'workspace_api')),
    decided_at           TIMESTAMPTZ,
    decline_reason       TEXT        CHECK (char_length(decline_reason) <= 500),
    override_free_mail   BOOLEAN     NOT NULL DEFAULT false,
    sale_ref             TEXT,
    created_at           TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at           TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT application_decision_is_whole
        CHECK ((decided_by IS NULL) = (decided_at IS NULL)),
    CONSTRAINT application_approval_is_whole
        CHECK (status NOT IN ('approved', 'paid', 'started', 'ended', 'cancelled')
               OR (scheduled_start IS NOT NULL AND start_basis IS NOT NULL AND fee_minor IS NOT NULL
                   AND fee_currency IS NOT NULL AND pay_by IS NOT NULL AND decided_by IS NOT NULL)),
    CONSTRAINT application_free_mail_was_overridden
        CHECK (status NOT IN ('approved', 'paid', 'started', 'ended', 'cancelled')
               OR NOT free_mail OR override_free_mail)
);

-- One trial per company per seller (FR-006), whatever two approvals do at once.
CREATE UNIQUE INDEX IF NOT EXISTS application_one_per_company
    ON p_trials.application (provider_key, company_key)
    WHERE status IN ('approved', 'paid', 'started', 'ended');

-- One open application per applicant per seller: a second click finds the first.
CREATE UNIQUE INDEX IF NOT EXISTS application_one_open
    ON p_trials.application (seller_handle, buyer_account) WHERE status = 'applied';

CREATE INDEX IF NOT EXISTS application_by_seller
    ON p_trials.application (seller_handle, created_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS application_by_applicant
    ON p_trials.application (buyer_account, created_at DESC, id DESC);
