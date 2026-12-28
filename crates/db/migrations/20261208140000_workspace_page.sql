-- SPDX-License-Identifier: Apache-2.0
-- A provider's public page (spec 046): `now.ever.co/{handle}` for a seller workspace, listing the
-- sellers it owns.
--
-- ## One handle space, by holding the name in the table that already is one
--
-- Handles live in `account.handle`: its unique constraint is the availability check a race cannot
-- slip past, the confusable fold compares against it, and retirement is keyed on it (D84, D88,
-- D97 §4). A second column of names on `workspace` would need all three taught about it, and a
-- cross-table uniqueness no constraint can state.
--
-- So the page's name is held by an ACCOUNT the workspace owns — `page_account_id` — claimed
-- through the claim's own function. That account is not a seller: it has no creation request row
-- (so no workspace route can reach it), no card and no listing, and it is created deactivated, the
-- state in which a handle takes no sale and no rank (spec 034 US9). Everything that already
-- protects a seller's handle protects the page's, with nothing new to keep in step.
--
-- `page_name` is the name the page shows. It holds PUBLISHED bytes only: the name is screened like
-- a seller's display name (D85), and a held one is never written, so NULL means "no page yet".

ALTER TABLE workspace ADD COLUMN IF NOT EXISTS page_account_id TEXT REFERENCES account (id);
ALTER TABLE workspace ADD COLUMN IF NOT EXISTS page_name TEXT;

DO $$
BEGIN
    ALTER TABLE workspace ADD CONSTRAINT workspace_page_name_length
        CHECK (page_name IS NULL OR char_length(btrim(page_name)) BETWEEN 1 AND 60);
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

-- One page account per workspace, and one workspace per page account.
CREATE UNIQUE INDEX IF NOT EXISTS workspace_page_account
    ON workspace (page_account_id) WHERE page_account_id IS NOT NULL;
