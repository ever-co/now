-- Mail delivery through Resend (D13's delivery half, plugin-owned per D70).
--
-- `mail_outbox` (core) says WHAT to send and, through `sent_at`, whether it was. This table is the
-- delivery ledger beside it: how many times the provider was asked, when it may be asked again,
-- what it last answered, and the id it gave when it accepted. It lives in this plugin's own schema
-- because the attempt history belongs to the provider that made the attempts — compile the plugin
-- out and the core outbox is untouched.
--
-- One row per `mail_outbox` row the drain has ever touched. A mail with no row here has never been
-- attempted; `sent_at` on the outbox row is the only marker of success, and it is set in the same
-- transaction as the row here, so the two cannot disagree.

CREATE SCHEMA IF NOT EXISTS p_mail_resend;

CREATE TABLE p_mail_resend.delivery (
    outbox_id       BIGINT      PRIMARY KEY,
    -- How many times the provider has been asked about THIS mail. The backoff ladder and the
    -- attempt budget are computed from this. A refusal of the caller — a bad key, a spent quota —
    -- does not count: nothing about the mail was wrong.
    attempts        INTEGER     NOT NULL DEFAULT 0,
    -- The drain does not claim a row before this instant. Advanced on every retryable failure,
    -- and by the provider hold when the caller was refused.
    next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- What the provider last answered, for the operator. NULL after a success.
    last_error      TEXT,
    -- The provider's own id for the accepted mail — the handle into its console.
    provider_id     TEXT,
    -- Set when the drain stopped trying: a permanent refusal, the attempt budget spent, or a row
    -- already older than a day when the drain first reached it. The row stays, unsent and
    -- visible; an operator who has fixed the cause re-arms it with
    --   UPDATE p_mail_resend.delivery
    --      SET given_up_at = NULL, attempts = 0, next_attempt_at = now()
    --    WHERE outbox_id = …;
    -- `attempts = 0` is not optional: without it a budget-exhausted row gets exactly one more try.
    -- Resend forgets an idempotency key 24 hours after it was last used, so a re-arm that late is
    -- a real second send — read `last_error` before re-arming a row the provider may have accepted.
    given_up_at     TIMESTAMPTZ,
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX delivery_due ON p_mail_resend.delivery (next_attempt_at) WHERE given_up_at IS NULL;

-- Delivery starts from now, less a day — the drain's own MAX_AGE, applied once in bulk.
-- Everything unsent at the moment this plugin is installed was queued when nothing could send it:
-- magic links whose fifteen-minute tokens expired long ago, and event mails about auctions that
-- have moved on. A fresh deploy that suddenly mailed weeks of that history would be a bug wearing
-- a backfill's face. Rows older than a day are not deleted; they are recorded as given up, with
-- the reason, and an operator who disagrees can re-arm any of them with the statement above.
-- Rows younger than a day are left to the drain, which applies the same cutoff row by row — so a
-- login link issued during the deploy still goes out.
INSERT INTO p_mail_resend.delivery (outbox_id, attempts, last_error, given_up_at)
SELECT id, 0,
       'queued more than 24 hours before the mail-resend plugin was installed; not sent by design',
       now()
  FROM mail_outbox
 WHERE sent_at IS NULL
   AND created_at < now() - interval '24 hours'
ON CONFLICT DO NOTHING;
