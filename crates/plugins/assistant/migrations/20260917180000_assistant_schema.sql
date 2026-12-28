-- SPDX-License-Identifier: Apache-2.0
-- The assistant's schema (spec 021 data-model.md; proposal P-021-04 puts it in `p_assistant`).
--
-- Every table the assistant stores lands in this one migration, so the modules that fill them in
-- never race each other for a second one. The shapes follow spec 021's data model and its JSON
-- contracts (`conversation`, `action-preview`, `gateway-accounting`) field for field; where the
-- database can hold an invariant those documents state, it holds it here rather than trusting
-- every writer to remember.
--
-- The rulings the shape carries:
--
--   D105  the assistant is sign-in only: `scope_kind` has one value, `account`, and nothing here
--         can hold a signed-out caller.
--   D107  a chat is kept until its account deletes it, with no clock on it, so there is no expiry
--         column; deleting hides it at once (`deleting`) and the live copy is purged before the
--         next backup. What is recorded about a model call is usage only: `attempt_group` and
--         `model_attempt` carry no text, and no foreign key reaches them from a conversation's
--         delete, so usage rows are kept when a chat is deleted until the owner rules otherwise.
--         They name their chat by opaque id, so the ruling can still reach the rows of a chat
--         purged before it, whichever way it goes.
--         OG021-03 still names a Feature 012 policy digest for history, so the policy reference
--         keeps that shape and `history_available` cannot be true without it.
--
--   🛑 D107 "History still cannot ship": `conversation` and `message` keep chat text, and "a
--         history table shipped ahead of that contract is the defect the gate matrix exists to
--         reject". So this file merges only once OG021-03's artifact exists: the Feature 012 policy
--         digest, or the owner's approval of re-anchoring the gate on D107 (proposal P-021-01).
--         Approving the spec 021 package alone is not enough. If the answer is P-021-01, the
--         `retention_policy_source` CHECKs below change in this file BEFORE it merges, not in a
--         second migration.
--   D106  assistant spend is integer micro-USD (never on the money ledger, P-021-03), counted per
--         UTC day against an account bucket AND the site bucket, and no bucket may exceed
--         50,000,000 micros (USD 50) or be written in any other currency.
--   D108  a change the assistant prepares is a preview the person confirms on the web; a floor,
--         paid-after-work or access-detail change is higher risk, and a floor or paid-after-work
--         change carries the buyer-pay quote.
--   D109  a chat message carries at most four Feature 027 upload ids (P-021-15), never file bytes.
--
-- 🛑 No foreign key leaves `p_assistant`. Accounts, uploads and action runs belong to other owners,
-- and a plugin that can be compiled out cannot hold a constraint on a table it does not own.

CREATE SCHEMA IF NOT EXISTS p_assistant;

-- Whether every item of a text array matches `pattern`, with no NULL and no repeat: the contracts'
-- `uniqueItems` plus an item pattern, which a CHECK cannot say with a subquery of its own.
CREATE OR REPLACE FUNCTION p_assistant.is_distinct_set(items TEXT[], pattern TEXT) RETURNS boolean
    LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT count(*) = count(DISTINCT item)
       AND count(*) FILTER (WHERE item IS NULL OR item !~ pattern) = 0
      FROM unnest(items) AS item
$$;

-- ─────────────────────────────────────────────────────────────────────────────────────────────
-- A deletion receipt: the non-content record a delete leaves behind — when it was asked for, under
-- which retention policy, whether the purge finished, and an audit id. It names its conversation by
-- id only, with no foreign key, because it has to outlive whatever the purge does to that row.
-- ─────────────────────────────────────────────────────────────────────────────────────────────
CREATE TABLE IF NOT EXISTS p_assistant.deletion_receipt (
    id                       TEXT        PRIMARY KEY CHECK (id ~ '^[0-9A-HJKMNP-TV-Z]{26}$'),
    scope_kind               TEXT        NOT NULL CHECK (scope_kind = 'account'),
    scope_id                 TEXT        NOT NULL CHECK (scope_id <> ''),
    -- One receipt per conversation: asking twice is the same delete.
    conversation_id          TEXT        NOT NULL UNIQUE
                                         CHECK (conversation_id ~ '^[0-9A-HJKMNP-TV-Z]{26}$'),
    status                   TEXT        NOT NULL DEFAULT 'pending'
                                         CHECK (status IN ('pending', 'completed')),
    retention_policy_source  TEXT        CHECK (retention_policy_source = 'feature012'),
    retention_policy_version TEXT        CHECK (char_length(retention_policy_version) BETWEEN 1 AND 128),
    retention_policy_digest  TEXT        CHECK (retention_policy_digest ~ '^[a-f0-9]{64}$'),
    audit_id                 TEXT        NOT NULL CHECK (audit_id ~ '^[0-9A-HJKMNP-TV-Z]{26}$'),
    requested_at             TIMESTAMPTZ NOT NULL DEFAULT now(),
    completed_at             TIMESTAMPTZ,
    CONSTRAINT deletion_receipt_policy_whole CHECK (
        (retention_policy_source IS NULL AND retention_policy_version IS NULL
            AND retention_policy_digest IS NULL)
        OR (retention_policy_source IS NOT NULL AND retention_policy_version IS NOT NULL
            AND retention_policy_digest IS NOT NULL)),
    CONSTRAINT deletion_receipt_completed_at CHECK ((status = 'completed') = (completed_at IS NOT NULL)),
    CONSTRAINT deletion_receipt_completes_after_request CHECK (
        completed_at IS NULL OR completed_at >= requested_at)
);

-- The purge's own backlog, oldest first: what a purge-deadline alert reads.
CREATE INDEX IF NOT EXISTS deletion_receipt_pending
    ON p_assistant.deletion_receipt (requested_at) WHERE status = 'pending';
CREATE INDEX IF NOT EXISTS deletion_receipt_scope
    ON p_assistant.deletion_receipt (scope_kind, scope_id, requested_at DESC, id DESC);

-- ─────────────────────────────────────────────────────────────────────────────────────────────
-- A conversation, bound to exactly one signed-in account for its whole life.
--
-- `deleting` is the tombstone: from the moment a delete is asked for the conversation is absent
-- from every read. `deleted` is terminal and keeps the id so it is never reused; by then the title
-- is gone with the messages, because a title is the account's own words.
-- ─────────────────────────────────────────────────────────────────────────────────────────────
CREATE TABLE IF NOT EXISTS p_assistant.conversation (
    id                       TEXT        PRIMARY KEY CHECK (id ~ '^[0-9A-HJKMNP-TV-Z]{26}$'),
    scope_kind               TEXT        NOT NULL CHECK (scope_kind = 'account'),
    scope_id                 TEXT        NOT NULL CHECK (scope_id <> ''),
    status                   TEXT        NOT NULL DEFAULT 'active'
                                         CHECK (status IN ('active', 'archived', 'deleting', 'deleted')),
    title                    TEXT        CHECK (char_length(title) <= 120),
    -- The next durable sequence to hand out; allocated atomically, never moves backwards.
    next_sequence            BIGINT      NOT NULL DEFAULT 1 CHECK (next_sequence >= 1),
    -- True only with a retention policy beside it. This table exists only once OG021-03's artifact
    -- does (see the header), so the false default is the fail-closed value, not a way to keep chat
    -- text before history may ship.
    history_available        BOOLEAN     NOT NULL DEFAULT false,
    -- The retention policy history runs under, in the Feature 012 shape OG021-03 names. If the
    -- owner approves P-021-01 instead, the accepted source changes here before this file merges.
    retention_policy_source  TEXT        CHECK (retention_policy_source = 'feature012'),
    retention_policy_version TEXT        CHECK (char_length(retention_policy_version) BETWEEN 1 AND 128),
    retention_policy_digest  TEXT        CHECK (retention_policy_digest ~ '^[a-f0-9]{64}$'),
    created_at               TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at               TIMESTAMPTZ NOT NULL DEFAULT now(),
    deleted_at               TIMESTAMPTZ,
    deletion_receipt_id      TEXT        REFERENCES p_assistant.deletion_receipt (id),
    CONSTRAINT conversation_policy_whole CHECK (
        (retention_policy_source IS NULL AND retention_policy_version IS NULL
            AND retention_policy_digest IS NULL)
        OR (retention_policy_source IS NOT NULL AND retention_policy_version IS NOT NULL
            AND retention_policy_digest IS NOT NULL)),
    CONSTRAINT conversation_history_needs_policy CHECK (
        history_available = (retention_policy_source IS NOT NULL)),
    CONSTRAINT conversation_deleted_at_matches_status CHECK (
        (status IN ('deleting', 'deleted')) = (deleted_at IS NOT NULL)),
    CONSTRAINT conversation_receipt_only_once_deleting CHECK (
        status IN ('deleting', 'deleted') OR deletion_receipt_id IS NULL),
    CONSTRAINT conversation_deleted_has_receipt CHECK (
        status <> 'deleted' OR deletion_receipt_id IS NOT NULL),
    CONSTRAINT conversation_deleted_keeps_no_title CHECK (status <> 'deleted' OR title IS NULL),
    CONSTRAINT conversation_updated_after_created CHECK (updated_at >= created_at)
);

-- The history cursor, `(updated_at, id)` newest first, scope first. Partial: a conversation being
-- deleted or deleted is never listed, so it is never in the index a listing walks.
CREATE INDEX IF NOT EXISTS conversation_history_cursor
    ON p_assistant.conversation (scope_kind, scope_id, updated_at DESC, id DESC)
    WHERE status IN ('active', 'archived');
-- The purge's work queue.
CREATE INDEX IF NOT EXISTS conversation_deleting
    ON p_assistant.conversation (deleted_at) WHERE status = 'deleting';

CREATE OR REPLACE FUNCTION p_assistant.conversation_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.id IS DISTINCT FROM OLD.id
       OR NEW.scope_kind IS DISTINCT FROM OLD.scope_kind
       OR NEW.scope_id IS DISTINCT FROM OLD.scope_id
       OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
        RAISE EXCEPTION 'p_assistant.conversation: a conversation never changes scope';
    END IF;
    IF NEW.next_sequence < OLD.next_sequence THEN
        RAISE EXCEPTION 'p_assistant.conversation: next_sequence never moves backwards';
    END IF;
    -- Hidden at once means hidden for good: nothing leaves `deleting` except `deleted`, and nothing
    -- leaves `deleted`.
    IF OLD.status = 'deleted' AND NEW.status <> 'deleted' THEN
        RAISE EXCEPTION 'p_assistant.conversation: deleted is terminal';
    END IF;
    IF OLD.status = 'deleting' AND NEW.status NOT IN ('deleting', 'deleted') THEN
        RAISE EXCEPTION 'p_assistant.conversation: a conversation being deleted cannot come back';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS conversation_guard ON p_assistant.conversation;
CREATE TRIGGER conversation_guard
    BEFORE UPDATE ON p_assistant.conversation
    FOR EACH ROW EXECUTE FUNCTION p_assistant.conversation_guard();

-- ─────────────────────────────────────────────────────────────────────────────────────────────
-- One model response request, and each provider attempt inside it. USAGE ONLY: which model was
-- asked for and which host served it, the privacy filters sent, tokens, integer cost and timing.
-- There is no column here that can hold a prompt, an answer or an error body, and
-- `retry_reason` / `ambiguity_class` are identifiers, not free text.
-- ─────────────────────────────────────────────────────────────────────────────────────────────
CREATE TABLE IF NOT EXISTS p_assistant.attempt_group (
    id              TEXT        PRIMARY KEY CHECK (id ~ '^[0-9A-HJKMNP-TV-Z]{26}$'),
    scope_kind      TEXT        NOT NULL CHECK (scope_kind = 'account'),
    scope_id        TEXT        NOT NULL CHECK (scope_id <> ''),
    purpose         TEXT        NOT NULL DEFAULT 'assistant' CHECK (purpose = 'assistant'),
    -- The chat turn this request served, by opaque id, written when the group is created. Deliberately
    -- NOT a foreign key: a chat's delete must not cascade here, and a failed or empty turn leaves no
    -- message whose `attempt_group_id` could lead back. Whether a chat's delete also removes its usage
    -- rows is not ruled (D107), and this id is what keeps BOTH answers possible for every chat purged
    -- before the ruling — without it, "yes" could never find them. It is an id, never text: the
    -- deletion receipt already keeps the same id past the purge.
    conversation_id TEXT        CHECK (conversation_id ~ '^[0-9A-HJKMNP-TV-Z]{26}$'),
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS attempt_group_scope
    ON p_assistant.attempt_group (scope_kind, scope_id, created_at);
-- A chat's usage rows, found by the chat's id alone, whatever became of the chat.
CREATE INDEX IF NOT EXISTS attempt_group_conversation
    ON p_assistant.attempt_group (conversation_id) WHERE conversation_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS p_assistant.model_attempt (
    id                     TEXT        PRIMARY KEY CHECK (id ~ '^[0-9A-HJKMNP-TV-Z]{26}$'),
    attempt_group_id       TEXT        NOT NULL REFERENCES p_assistant.attempt_group (id),
    ordinal                INTEGER     NOT NULL CHECK (ordinal >= 1),
    routing_policy_version TEXT        NOT NULL CHECK (char_length(routing_policy_version) BETWEEN 1 AND 128),
    -- D104: an exact pinned id, never a moving `~…-latest` alias.
    requested_model        TEXT        NOT NULL CHECK (char_length(requested_model) BETWEEN 1 AND 128
                                                       AND requested_model !~ '^~'),
    -- What answered, as the response states it: the model, the host and any quantisation (D104).
    served_model           TEXT        CHECK (char_length(served_model) BETWEEN 1 AND 128),
    served_provider        TEXT        CHECK (char_length(served_provider) BETWEEN 1 AND 128),
    served_quantization    TEXT        CHECK (char_length(served_quantization) BETWEEN 1 AND 64),
    -- The privacy filters the request carried. A request without them is not an assistant request
    -- (D107 item 3), so it cannot be recorded as one either.
    data_collection        TEXT        NOT NULL CHECK (data_collection = 'deny'),
    zero_data_retention    BOOLEAN     NOT NULL CHECK (zero_data_retention),
    dispatch_phase         TEXT        NOT NULL DEFAULT 'not_sent'
                                       CHECK (dispatch_phase IN ('not_sent', 'send_started',
                                           'provider_accepted', 'streaming', 'terminal_observed',
                                           'usage_reconciled')),
    -- `empty_completion` is its own failure: an answer with no content is never shown (D104).
    outcome                TEXT        NOT NULL DEFAULT 'pending'
                                       CHECK (outcome IN ('pending', 'succeeded', 'empty_completion',
                                           'failed', 'cancelled')),
    retry_reason           TEXT        CHECK (retry_reason ~ '^[a-z][a-z0-9_]{0,63}$'),
    ambiguity_class        TEXT        CHECK (ambiguity_class ~ '^[a-z][a-z0-9_]{0,63}$'),
    provider_attempt_id    TEXT        CHECK (char_length(provider_attempt_id) BETWEEN 1 AND 256),
    input_tokens           BIGINT      CHECK (input_tokens >= 0),
    output_tokens          BIGINT      CHECK (output_tokens >= 0),
    reasoning_tokens       BIGINT      CHECK (reasoning_tokens >= 0),
    cost_micros            BIGINT      CHECK (cost_micros >= 0),
    currency               TEXT        NOT NULL DEFAULT 'USD' CHECK (currency = 'USD'),
    scale                  TEXT        NOT NULL DEFAULT 'one_currency_unit_equals_1000000_micros'
                                       CHECK (scale = 'one_currency_unit_equals_1000000_micros'),
    latency_ms             INTEGER     CHECK (latency_ms >= 0),
    started_at             TIMESTAMPTZ NOT NULL DEFAULT now(),
    ended_at               TIMESTAMPTZ,
    CONSTRAINT model_attempt_ordered UNIQUE (attempt_group_id, ordinal),
    CONSTRAINT model_attempt_ends_after_start CHECK (ended_at IS NULL OR ended_at >= started_at),
    CONSTRAINT model_attempt_settled_has_ended CHECK (outcome = 'pending' OR ended_at IS NOT NULL),
    CONSTRAINT model_attempt_success_names_served_model CHECK (
        outcome <> 'succeeded' OR served_model IS NOT NULL)
);

-- ─────────────────────────────────────────────────────────────────────────────────────────────
-- A message: append-only, one durable sequence per conversation.
-- ─────────────────────────────────────────────────────────────────────────────────────────────
CREATE TABLE IF NOT EXISTS p_assistant.message (
    id                     TEXT        PRIMARY KEY CHECK (id ~ '^[0-9A-HJKMNP-TV-Z]{26}$'),
    conversation_id        TEXT        NOT NULL
                                       REFERENCES p_assistant.conversation (id) ON DELETE CASCADE,
    sequence               BIGINT      NOT NULL CHECK (sequence >= 1),
    role                   TEXT        NOT NULL CHECK (role IN ('user', 'assistant', 'system_notice')),
    -- The v1 protocol has no voice value; a voice provenance is Feature 028's revision (D109).
    via                    TEXT        NOT NULL CHECK (via IN ('text', 'deterministic')),
    content                TEXT        NOT NULL CHECK (char_length(content) >= 1),
    content_digest         TEXT        NOT NULL CHECK (content_digest ~ '^[a-f0-9]{64}$'),
    client_idempotency_key TEXT        CHECK (char_length(client_idempotency_key) BETWEEN 16 AND 128),
    -- Feature 027 upload ids, by value. Never bytes; resolved only for the uploading account.
    attachment_ids         TEXT[]      NOT NULL DEFAULT '{}',
    prompt_policy_version  TEXT        CHECK (char_length(prompt_policy_version) BETWEEN 1 AND 128),
    -- The exact retrieval snapshot an answer cited.
    retrieval_snapshot_id  TEXT        CHECK (retrieval_snapshot_id ~ '^[0-9A-HJKMNP-TV-Z]{26}$'),
    attempt_group_id       TEXT        REFERENCES p_assistant.attempt_group (id),
    created_at             TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT message_sequence_unique UNIQUE (conversation_id, sequence),
    -- The protocol's bound on what a person may send in one message.
    CONSTRAINT message_user_content_bounded CHECK (role <> 'user' OR char_length(content) <= 20000),
    CONSTRAINT message_idempotency_is_a_user_send CHECK (
        role = 'user' OR client_idempotency_key IS NULL),
    CONSTRAINT message_attachments_bounded CHECK (
        cardinality(attachment_ids) <= 4 AND array_position(attachment_ids, NULL) IS NULL),
    -- The protocol's `attachment_ids`: opaque ids, each at most once.
    CONSTRAINT message_attachments_are_upload_ids CHECK (
        p_assistant.is_distinct_set(attachment_ids, '^[0-9A-HJKMNP-TV-Z]{26}$')),
    CONSTRAINT message_attachments_are_user_only CHECK (
        role = 'user' OR cardinality(attachment_ids) = 0),
    CONSTRAINT message_model_output_names_its_prompt CHECK (
        role <> 'assistant' OR via <> 'text' OR prompt_policy_version IS NOT NULL)
);

CREATE UNIQUE INDEX IF NOT EXISTS message_idempotency
    ON p_assistant.message (conversation_id, client_idempotency_key)
    WHERE client_idempotency_key IS NOT NULL;
CREATE INDEX IF NOT EXISTS message_attempt_group
    ON p_assistant.message (attempt_group_id) WHERE attempt_group_id IS NOT NULL;

CREATE OR REPLACE FUNCTION p_assistant.message_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'p_assistant.message is append-only: a message is never edited, only purged';
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS message_append_only ON p_assistant.message;
CREATE TRIGGER message_append_only
    BEFORE UPDATE ON p_assistant.message
    FOR EACH ROW EXECUTE FUNCTION p_assistant.message_append_only();

-- ─────────────────────────────────────────────────────────────────────────────────────────────
-- Spend (D106). A bucket is one scope's budget for one UTC day: the site's, or one account's.
-- A reservation counts an estimate against a bucket before dispatch and is closed exactly once
-- with what the provider actually billed. Every assistant request reserves against BOTH its
-- account bucket and the site bucket, so a reservation is one row per bucket.
--
-- The cap itself is not a CHECK on `reserved + spent`: the conditional UPDATE that reserves is what
-- refuses an overspend, and the truth of what a provider billed must always be recordable — a day
-- that reconciles above its cap is a defect to see, not a write to lose.
-- ─────────────────────────────────────────────────────────────────────────────────────────────
CREATE TABLE IF NOT EXISTS p_assistant.spend_bucket (
    id              TEXT        PRIMARY KEY CHECK (id ~ '^[0-9A-HJKMNP-TV-Z]{26}$'),
    -- Split by purpose, not by model: the moderation screen never reserves here (D106 constraint 1).
    purpose         TEXT        NOT NULL DEFAULT 'assistant' CHECK (purpose = 'assistant'),
    bucket_scope    TEXT        NOT NULL CHECK (bucket_scope IN ('account', 'site')),
    account_id      TEXT        CHECK (account_id <> ''),
    utc_day         DATE        NOT NULL,
    currency        TEXT        NOT NULL DEFAULT 'USD' CHECK (currency = 'USD'),
    scale           TEXT        NOT NULL DEFAULT 'one_currency_unit_equals_1000000_micros'
                                CHECK (scale = 'one_currency_unit_equals_1000000_micros'),
    -- Positive and finite, and never above USD 50: only a new owner ruling raises the ceiling.
    cap_micros      BIGINT      NOT NULL CHECK (cap_micros > 0 AND cap_micros <= 50000000),
    reserved_micros BIGINT      NOT NULL DEFAULT 0 CHECK (reserved_micros >= 0),
    spent_micros    BIGINT      NOT NULL DEFAULT 0 CHECK (spent_micros >= 0),
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT spend_bucket_scope_names_account CHECK ((bucket_scope = 'site') = (account_id IS NULL)),
    CONSTRAINT spend_bucket_one_per_day UNIQUE NULLS NOT DISTINCT (purpose, bucket_scope, account_id, utc_day),
    CONSTRAINT spend_bucket_scope_day UNIQUE (id, bucket_scope, utc_day)
);

-- A builder-set spend limit for one account, below the ceiling (D106 item 4).
CREATE TABLE IF NOT EXISTS p_assistant.account_limit (
    account_id       TEXT        PRIMARY KEY CHECK (account_id <> ''),
    purpose          TEXT        NOT NULL DEFAULT 'assistant' CHECK (purpose = 'assistant'),
    currency         TEXT        NOT NULL DEFAULT 'USD' CHECK (currency = 'USD'),
    daily_cap_micros BIGINT      NOT NULL CHECK (daily_cap_micros > 0 AND daily_cap_micros <= 50000000),
    created_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS p_assistant.spend_reservation (
    id                    TEXT        PRIMARY KEY CHECK (id ~ '^[0-9A-HJKMNP-TV-Z]{26}$'),
    attempt_group_id      TEXT        NOT NULL REFERENCES p_assistant.attempt_group (id),
    bucket_id             TEXT        NOT NULL,
    purpose               TEXT        NOT NULL DEFAULT 'assistant' CHECK (purpose = 'assistant'),
    bucket_scope          TEXT        NOT NULL CHECK (bucket_scope IN ('account', 'site')),
    -- The day this reservation counts against. Usage billed after midnight still lands here.
    utc_day               DATE        NOT NULL,
    currency              TEXT        NOT NULL DEFAULT 'USD' CHECK (currency = 'USD'),
    scale                 TEXT        NOT NULL DEFAULT 'one_currency_unit_equals_1000000_micros'
                                      CHECK (scale = 'one_currency_unit_equals_1000000_micros'),
    estimated_micros      BIGINT      NOT NULL CHECK (estimated_micros >= 0),
    actual_micros         BIGINT      CHECK (actual_micros >= 0),
    released_micros       BIGINT      NOT NULL DEFAULT 0
                                      CHECK (released_micros >= 0 AND released_micros <= estimated_micros),
    status                TEXT        NOT NULL DEFAULT 'reserved'
                                      CHECK (status IN ('reserved', 'dispatching', 'provider_ambiguous',
                                          'reconciling', 'closed', 'cancelled')),
    dispatch_phase        TEXT        NOT NULL DEFAULT 'not_sent'
                                      CHECK (dispatch_phase IN ('not_sent', 'send_started',
                                          'provider_accepted', 'streaming', 'terminal_observed',
                                          'usage_reconciled')),
    provider_attempt_id   TEXT        CHECK (char_length(provider_attempt_id) BETWEEN 1 AND 256),
    lease_owner_id        TEXT        CHECK (lease_owner_id ~ '^[0-9A-HJKMNP-TV-Z]{26}$'),
    lease_generation      BIGINT      CHECK (lease_generation >= 1),
    lease_expires_at      TIMESTAMPTZ,
    reconciliation_due_at TIMESTAMPTZ,
    created_at            TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at            TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- The scope and the day are the bucket's own, not a second copy that could disagree with it.
    CONSTRAINT spend_reservation_bucket FOREIGN KEY (bucket_id, bucket_scope, utc_day)
        REFERENCES p_assistant.spend_bucket (id, bucket_scope, utc_day),
    CONSTRAINT spend_reservation_once_per_bucket UNIQUE (attempt_group_id, bucket_id),
    CONSTRAINT spend_reservation_lease_whole CHECK (
        (lease_owner_id IS NULL AND lease_generation IS NULL AND lease_expires_at IS NULL)
        OR (lease_owner_id IS NOT NULL AND lease_generation IS NOT NULL
            AND lease_expires_at IS NOT NULL)),
    CONSTRAINT spend_reservation_ambiguity_is_leased CHECK (
        status NOT IN ('provider_ambiguous', 'reconciling')
        OR (provider_attempt_id IS NOT NULL AND lease_owner_id IS NOT NULL
            AND reconciliation_due_at IS NOT NULL)),
    CONSTRAINT spend_reservation_closed_is_reconciled CHECK (
        status <> 'closed'
        OR (dispatch_phase = 'usage_reconciled' AND actual_micros IS NOT NULL
            AND lease_owner_id IS NULL AND reconciliation_due_at IS NULL)),
    CONSTRAINT spend_reservation_cancelled_before_send CHECK (
        status <> 'cancelled'
        OR (dispatch_phase = 'not_sent' AND actual_micros = 0
            AND lease_owner_id IS NULL AND reconciliation_due_at IS NULL))
);

CREATE INDEX IF NOT EXISTS spend_reservation_by_bucket
    ON p_assistant.spend_reservation (bucket_id);
CREATE INDEX IF NOT EXISTS spend_reservation_reconciliation_due
    ON p_assistant.spend_reservation (reconciliation_due_at)
    WHERE status IN ('provider_ambiguous', 'reconciling');
CREATE INDEX IF NOT EXISTS spend_reservation_lease_expiry
    ON p_assistant.spend_reservation (lease_expires_at)
    WHERE status IN ('reserved', 'dispatching') AND lease_expires_at IS NOT NULL;

CREATE OR REPLACE FUNCTION p_assistant.spend_reservation_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.attempt_group_id IS DISTINCT FROM OLD.attempt_group_id
       OR NEW.bucket_id IS DISTINCT FROM OLD.bucket_id
       OR NEW.bucket_scope IS DISTINCT FROM OLD.bucket_scope
       OR NEW.utc_day IS DISTINCT FROM OLD.utc_day
       OR NEW.estimated_micros IS DISTINCT FROM OLD.estimated_micros
       OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
        RAISE EXCEPTION
            'p_assistant.spend_reservation: the bucket, the day and the estimate are fixed when it is taken';
    END IF;
    IF OLD.status IN ('closed', 'cancelled') AND NEW.status IS DISTINCT FROM OLD.status THEN
        RAISE EXCEPTION 'p_assistant.spend_reservation: a closed or cancelled reservation stays closed';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS spend_reservation_guard ON p_assistant.spend_reservation;
CREATE TRIGGER spend_reservation_guard
    BEFORE UPDATE ON p_assistant.spend_reservation
    FOR EACH ROW EXECUTE FUNCTION p_assistant.spend_reservation_guard();

-- ─────────────────────────────────────────────────────────────────────────────────────────────
-- An action preview (D108): the server-built before/after for a change the person confirms on the
-- web. Non-authoritative — executing it is the action layer's, and a preview stores only the run
-- id it produced. It follows its chat: deleting the conversation deletes its previews.
-- ─────────────────────────────────────────────────────────────────────────────────────────────
CREATE TABLE IF NOT EXISTS p_assistant.action_preview (
    id                         TEXT        PRIMARY KEY CHECK (id ~ '^[0-9A-HJKMNP-TV-Z]{26}$'),
    scope_kind                 TEXT        NOT NULL CHECK (scope_kind = 'account'),
    scope_id                   TEXT        NOT NULL CHECK (scope_id <> ''),
    conversation_id            TEXT        NOT NULL
                                           REFERENCES p_assistant.conversation (id) ON DELETE CASCADE,
    message_id                 TEXT        NOT NULL
                                           REFERENCES p_assistant.message (id) ON DELETE CASCADE,
    action_id                  TEXT        NOT NULL CHECK (char_length(action_id) BETWEEN 3 AND 128
                                               AND action_id ~ '^[a-z][a-z0-9]*(\.[a-z][a-z0-9_]*)+$'),
    contract_version           INTEGER     NOT NULL CHECK (contract_version >= 1),
    manifest_digest            TEXT        NOT NULL CHECK (manifest_digest ~ '^[a-f0-9]{64}$'),
    side_effect_class          TEXT        NOT NULL DEFAULT 'non_money_write'
                                           CHECK (side_effect_class = 'non_money_write'),
    input_schema_digest        TEXT        NOT NULL CHECK (input_schema_digest ~ '^[a-f0-9]{64}$'),
    input_fingerprint_sha256   TEXT        NOT NULL CHECK (input_fingerprint_sha256 ~ '^[a-f0-9]{64}$'),
    target_binding_digest      TEXT        NOT NULL CHECK (target_binding_digest ~ '^[a-f0-9]{64}$'),
    -- Optional: the preview binds a target digest and may also bind a generation (P-021-10).
    expected_target_generation BIGINT      CHECK (expected_target_generation >= 1),
    policy_version_id          TEXT        NOT NULL CHECK (policy_version_id ~ '^[0-9A-HJKMNP-TV-Z]{26}$'),
    required_capabilities      TEXT[]      NOT NULL CHECK (
                                               cardinality(required_capabilities) BETWEEN 1 AND 32
                                               AND array_position(required_capabilities, NULL) IS NULL),
    risk_class                 TEXT        NOT NULL CHECK (risk_class IN ('normal', 'higher')),
    reversibility              TEXT        NOT NULL
                                           CHECK (reversibility IN ('reversible', 'compensatable', 'final')),
    -- What buyers will pay, from the canonical fee quote, and when it applies (D108 constraint 3).
    buyer_pay_quote_ref        TEXT        CHECK (buyer_pay_quote_ref ~ '^[0-9A-HJKMNP-TV-Z]{26}$'),
    buyer_pay_currency         TEXT        CHECK (buyer_pay_currency ~ '^[A-Z]{3}$'),
    buyer_pay_total_minor      BIGINT      CHECK (buyer_pay_total_minor >= 0),
    buyer_pay_applies_to       TEXT        CHECK (buyer_pay_applies_to IN ('next_auction',
                                               'open_auction_and_next')),
    changes                    JSONB       NOT NULL,
    impacts                    JSONB       NOT NULL,
    confirmation_surface       TEXT        NOT NULL DEFAULT 'web' CHECK (confirmation_surface = 'web'),
    status                     TEXT        NOT NULL DEFAULT 'prepared'
                                           CHECK (status IN ('prepared', 'confirmed', 'expired',
                                               'superseded', 'denied')),
    expires_at                 TIMESTAMPTZ NOT NULL,
    -- Set once, when the Confirm claims the preview: at most one activation ever runs.
    consumed_at                TIMESTAMPTZ,
    confirmed_action_run_id    TEXT        CHECK (confirmed_action_run_id ~ '^[0-9A-HJKMNP-TV-Z]{26}$'),
    created_at                 TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- CASE, not AND: SQL does not promise to stop at the first false operand, and
    -- `jsonb_array_length` raises on a non-array instead of answering false.
    CONSTRAINT action_preview_changes_shape CHECK (
        CASE WHEN jsonb_typeof(changes) = 'array' THEN
            jsonb_array_length(changes) BETWEEN 1 AND 100
            AND NOT jsonb_path_exists(changes,
                '$[*] ? (@.type() != "object" || !exists(@.path) || !exists(@.before) || !exists(@.after))')
            AND NOT jsonb_path_exists(changes,
                '$[*].path ? (@.type() != "string" || !(@ like_regex "^/.{0,255}$" flag "s"))')
        ELSE false END),
    CONSTRAINT action_preview_impacts_shape CHECK (
        CASE WHEN jsonb_typeof(impacts) = 'array' THEN
            jsonb_array_length(impacts) BETWEEN 1 AND 20
            AND NOT jsonb_path_exists(impacts,
                '$[*] ? (@.type() != "string" || !(@ like_regex "^.{1,255}.{0,45}$" flag "s"))')
        ELSE false END),
    -- The contract's capability names: each matches its pattern and is listed once.
    CONSTRAINT action_preview_capabilities_shape CHECK (
        p_assistant.is_distinct_set(required_capabilities, '^[a-z][a-z0-9_.:-]{1,127}$')),
    CONSTRAINT action_preview_quote_whole CHECK (
        (buyer_pay_quote_ref IS NULL AND buyer_pay_currency IS NULL
            AND buyer_pay_total_minor IS NULL AND buyer_pay_applies_to IS NULL)
        OR (buyer_pay_quote_ref IS NOT NULL AND buyer_pay_currency IS NOT NULL
            AND buyer_pay_total_minor IS NOT NULL AND buyer_pay_applies_to IS NOT NULL)),
    -- D108 items 3 and 4: any of these fields changing makes the whole preview higher risk.
    CONSTRAINT action_preview_higher_risk_fields CHECK (
        risk_class = 'higher'
        OR NOT jsonb_path_exists(changes,
            '$[*] ? (@.path == "/floor_minor" || @.path == "/escrow" || @.path == "/access_endpoint" || @.path == "/access_docs_url" || @.path == "/access_notes")')),
    -- D108 item 3: a floor or paid-after-work change shows what buyers will pay.
    CONSTRAINT action_preview_floor_carries_quote CHECK (
        buyer_pay_quote_ref IS NOT NULL
        OR NOT jsonb_path_exists(changes, '$[*] ? (@.path == "/floor_minor" || @.path == "/escrow")')),
    CONSTRAINT action_preview_confirmed_names_run CHECK (
        (status = 'confirmed') = (confirmed_action_run_id IS NOT NULL)),
    CONSTRAINT action_preview_confirmed_was_consumed CHECK (status <> 'confirmed' OR consumed_at IS NOT NULL),
    CONSTRAINT action_preview_expires_after_creation CHECK (expires_at > created_at)
);

CREATE INDEX IF NOT EXISTS action_preview_open
    ON p_assistant.action_preview (conversation_id, action_id) WHERE status = 'prepared';
CREATE INDEX IF NOT EXISTS action_preview_message
    ON p_assistant.action_preview (message_id);
