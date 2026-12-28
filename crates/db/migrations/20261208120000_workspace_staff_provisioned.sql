-- SPDX-License-Identifier: Apache-2.0
-- A workspace staff provisioned for its owner (spec 045): the roster import creates the workspace
-- and its seller accounts before the owner has signed in, so there is no acceptance of the seller
-- terms to record yet.
--
-- Until now `workspace.tos_version` and `tos_accepted_at` were NOT NULL, because the only way a
-- workspace came to exist was its owner opening it in the console and accepting the terms in the
-- same request (spec 034 FR-002). An import run by an operator has no such act to record, and
-- writing one would be a record of something that did not happen. So both columns become nullable:
-- NULL means "provisioned, the owner has not accepted yet", and the owner's own accept of the
-- workspace (signed in with their own mailbox) writes them.
--
-- Both or neither: a version with no moment, or a moment with no version, is not an acceptance.
-- Guarded so a re-run of this file (a restored database) does not fail on an existing constraint.

ALTER TABLE workspace ALTER COLUMN tos_version DROP NOT NULL;
ALTER TABLE workspace ALTER COLUMN tos_accepted_at DROP NOT NULL;

DO $$
BEGIN
    ALTER TABLE workspace ADD CONSTRAINT workspace_seller_terms_whole
        CHECK ((tos_version IS NULL) = (tos_accepted_at IS NULL));
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;
