-- SPDX-License-Identifier: Apache-2.0
-- An authenticator begun over a live one (spec 047).
--
-- Replacing a factor used to overwrite its seed at once, so a person who began a replacement and did
-- not finish had no factor and no working recovery code. The new seed and its set of recovery codes
-- now wait here, sealed like the live one, and take its place when a code from the new authenticator
-- confirms them.
--
-- All four are set or none is.

ALTER TABLE account_totp ADD COLUMN IF NOT EXISTS pending_cipher BYTEA;
ALTER TABLE account_totp ADD COLUMN IF NOT EXISTS pending_nonce BYTEA;
ALTER TABLE account_totp ADD COLUMN IF NOT EXISTS pending_key_id TEXT;
ALTER TABLE account_totp ADD COLUMN IF NOT EXISTS pending_set_id TEXT;
DO $$
BEGIN
    ALTER TABLE account_totp ADD CONSTRAINT account_totp_pending_whole
        CHECK (num_nulls(pending_cipher, pending_nonce, pending_key_id, pending_set_id) IN (0, 4));
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;
