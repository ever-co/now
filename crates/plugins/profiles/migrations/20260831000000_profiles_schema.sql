-- Profiles — the identity card behind now.ever.co/{handle} (rulings D45/D58).
--
-- This plugin stores PRESENTATION for a handle the core account table owns. No FK across
-- schemas, deliberately: plugin isolation (D70) — the handle is a foreign identity referenced
-- by value, exactly as the auction's `seller` column does it.

CREATE SCHEMA IF NOT EXISTS p_profiles;

CREATE TABLE p_profiles.profile (
    handle       TEXT PRIMARY KEY,
    display_name TEXT,
    bio          TEXT,
    -- D54: human and agent sellers are marked apart everywhere they appear.
    kind         TEXT NOT NULL DEFAULT 'human' CHECK (kind IN ('human', 'agent')),
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Typed links (D45): a capped, ordered list. `kind` is the TYPE (github, website, …) validated
-- in code against the allowlist, so adding a type is a code change, not a migration.
--
-- `id` is the public click identity — `/out/{id}` redirects through it — and it SURVIVES edits
-- of the surrounding list (store::replace_links reuses the id when kind+url are unchanged), so
-- a link an agent scraped yesterday still resolves after the seller reorders their card.
--
-- `verified_at` is D58's slot: set only by a Connect-to-verify flow, never by the editor.
CREATE TABLE p_profiles.link (
    id          TEXT PRIMARY KEY,
    handle      TEXT NOT NULL,
    kind        TEXT NOT NULL,
    url         TEXT NOT NULL,
    label       TEXT,
    position    SMALLINT NOT NULL,
    verified_at TIMESTAMPTZ,
    clicks      BIGINT NOT NULL DEFAULT 0,
    UNIQUE (handle, position)
);
