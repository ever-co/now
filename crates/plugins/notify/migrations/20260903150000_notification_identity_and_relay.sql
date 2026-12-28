-- One logical notification per (catalogue entry, source fact, recipient) — 019 FR-004.
--
-- # Why `p_notify.done` was not enough, and stays
--
-- `done` is keyed on the OUTBOX ROW. It answers "has this row been fanned out", which is exactly
-- the right question for a stream consumer and exactly the wrong one for a person's inbox: a
-- domain fact re-emitted into the outbox — a replayed job, a re-run close, a backfill — is a NEW
-- row with a new ULID, so `done` is empty for it and the fan-out mails the same person the same
-- thing again. FR-004 says a logical intent is unique by the SOURCE fact and the audience, not by
-- the transport, and this table is that key.
--
-- Both markers exist because they answer different questions and their answers can legitimately
-- differ: an outbox row can be handled and produce no mail at all (a guest bidder has no address),
-- and one source fact can be carried by two outbox rows. `done` still bounds the pass's work;
-- this table bounds what a person receives.
--
-- # The dedupe key is the fact, chosen per event type
--
-- `source_key` is whatever identifies the DOMAIN fact: the round for a close, the movement key for
-- a displacement or a refund, the slot for a contact exchange or a case, the message id for a
-- relay message. It is deliberately not the outbox id and deliberately not a hash of the payload
-- — a payload gains fields over time and a hash would re-notify everybody the day one did.

CREATE TABLE IF NOT EXISTS p_notify.notification (
    -- The catalogue version in force when this was decided (FR-004). Part of the key so a
    -- deliberate catalogue bump can re-address an audience without a migration.
    catalogue_version TEXT        NOT NULL,
    -- `N4`, `N5`, `N7`, `N9`, `RELAY`, …
    entry_id          TEXT        NOT NULL,
    -- The domain fact this notification is about.
    source_key        TEXT        NOT NULL,
    -- Which side of that fact was addressed: buyer | seller | displaced_bidder | payer.
    audience_role     TEXT        NOT NULL,
    -- The resolved address. In the key because an account that changes address is a different
    -- delivery, and because a two-party notification writes two rows for one source fact.
    recipient         TEXT        NOT NULL,
    -- The outbox row that produced it, for audit. NOT part of the key: that is the whole point.
    outbox_id         TEXT        NOT NULL,
    -- The `mail_outbox` row written for it.
    mail_id           BIGINT,
    created_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (catalogue_version, entry_id, source_key, audience_role, recipient)
);

CREATE INDEX IF NOT EXISTS notification_by_outbox ON p_notify.notification (outbox_id);

-- The relay (D86 §2): a channel between the two parties of a sale, carried and kept by Ever Now.
--
-- D86 consequence 5 is why this is stored rather than merely forwarded: a seller who holds the
-- buyer's address can press them about a refusal off-platform and unlogged, and the relay thread
-- is the record a dispute can actually be reviewed against. So the message body lives here, the
-- mail is a copy, and deleting the copy loses nothing.
CREATE TABLE IF NOT EXISTS p_notify.relay_message (
    id          TEXT        PRIMARY KEY,
    -- The slot the thread belongs to. One thread per slot: the parties met over a booking, and a
    -- thread that outlived its booking would be a messaging product nobody ruled.
    slot_id     TEXT        NOT NULL,
    -- The account that wrote it, and which side of the sale they were on.
    sender      TEXT        NOT NULL,
    sender_role TEXT        NOT NULL CHECK (sender_role IN ('buyer', 'seller')),
    -- The account the message is addressed to — resolved when it was written, so a later change
    -- of counterparty cannot re-address history.
    recipient   TEXT        NOT NULL,
    body        TEXT        NOT NULL CHECK (length(body) BETWEEN 1 AND 4000),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS relay_thread ON p_notify.relay_message (slot_id, created_at);
-- The rate limit's only query: how many has this sender written lately, anywhere.
CREATE INDEX IF NOT EXISTS relay_by_sender ON p_notify.relay_message (sender, created_at DESC);
