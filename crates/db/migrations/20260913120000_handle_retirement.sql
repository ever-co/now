-- D88's handle retirement: a name that was someone's and can never quietly become someone else's.
--
-- # Why a separate table rather than a column on `account`
--
-- The account may be gone. Retirement outlives whoever held the handle — that is the whole point:
-- the guarantee is about the NAME, not about the row that used to own it. A nullable
-- `retired_at` on `account` would disappear with the account and take the guarantee with it, and
-- it could not hold a generation counter for a name that has been retired more than once.
--
-- There is no foreign key to `account` for the same reason. `prior_account` is recorded as plain
-- text so the retirement survives its subject, and it is PRIVATE: no public read projects it (spec
-- 007 data-model — *"retirement reason, prior owner and release eligibility remain private"*).
--
-- # Immutable, enforced here
--
-- D88 says the generation is immutable. A comment saying so is a wish; the trigger below is the
-- fact. UPDATE and DELETE are both refused at the table, so a retirement cannot be edited into
-- looking like it never happened — including by a future migration author who did not read this
-- file, which is the reader this rule is written for.
--
-- # The release surface that deliberately does not exist
--
-- Spec 007's plan: *"Apply D88 without creating a release surface."* There is no `released_at`, no
-- `release()` function and no staff route. Retired release waits on a distinct audited Feature 011
-- capability (`identity.handle.release_retired@1`, already declared in `crates/auth/src/scopes.rs`
-- and reachable by nothing). Adding a column here in anticipation would be the release surface.

CREATE TABLE IF NOT EXISTS handle_retirement (
    -- The folded, lowercase handle — the same form `account.handle` stores and every lookup folds
    -- to. A retirement recorded in mixed case would be a retirement nothing could find.
    handle        text PRIMARY KEY CHECK (handle = lower(handle)),
    -- Which life of this name ended. 1 for the first retirement; a reissue (if one is ever
    -- authorised) starts generation 2 and inherits nothing, so historic rows cannot be made to
    -- look current by a name coming back.
    generation    integer NOT NULL DEFAULT 1 CHECK (generation >= 1),
    retired_at    timestamptz NOT NULL DEFAULT now(),
    -- PRIVATE. Never projected by a public read. Nullable because a retirement is valid without
    -- either: the public answer is reason-free by policy, so the reason is an operator's note, not
    -- a required field.
    reason        text,
    prior_account text
);

-- Immutability, at the table rather than in a docstring.
CREATE OR REPLACE FUNCTION handle_retirement_is_immutable() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'handle_retirement is immutable (D88): % on % is refused', TG_OP, OLD.handle;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS handle_retirement_no_update ON handle_retirement;
CREATE TRIGGER handle_retirement_no_update
    BEFORE UPDATE OR DELETE ON handle_retirement
    FOR EACH ROW EXECUTE FUNCTION handle_retirement_is_immutable();

-- The backstop the application cannot talk its way around.
--
-- `ever_now_auth::claim_handle` refuses a retired name, and `POST /v1/handles/claim` answers 410
-- before it gets there. Both are application code, and D88 is explicit that *no* compatibility
-- path or direct SQL grant may reassign a retired handle — which means the guarantee cannot live
-- only in the application. This trigger is what makes an `UPDATE account SET handle = …` typed
-- into psql fail too.
CREATE OR REPLACE FUNCTION account_handle_not_retired() RETURNS trigger AS $$
BEGIN
    IF NEW.handle IS NOT NULL
       AND EXISTS (SELECT 1 FROM handle_retirement WHERE handle = NEW.handle) THEN
        RAISE EXCEPTION 'handle % is retired (D88) and cannot be claimed or reassigned', NEW.handle;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS account_handle_not_retired_trigger ON account;
CREATE TRIGGER account_handle_not_retired_trigger
    BEFORE INSERT OR UPDATE OF handle ON account
    FOR EACH ROW EXECUTE FUNCTION account_handle_not_retired();
