-- The FIRST scope grant (D82 section 4). Run BY HAND, once, against the target database.
--
-- Why this file exists rather than a route: `scope.grant` is implied by no other scope, so there
-- is nobody who can grant it without already holding it. Somebody has to write the first row
-- outside the application, and that somebody should be doing it from a statement that has been
-- read, reviewed and executed before -- not one improvised at a psql prompt on a bad day.
--
--   psql "$DATABASE_URL" -v owner_email="'owner@example.com'" \
--        -f crates/db/bootstrap/staff_scope_bootstrap.sql
--
-- or, from any driver, as one statement with the address bound to $1. It is idempotent: re-running
-- it grants nothing twice and audits nothing twice.
--
-- Three properties it is worth knowing you are choosing:
--
-- 1. `granted_by` is the account ITSELF. There is no prior grantor; naming one would be a lie in
--    the audit, and the audit is the entire point of this capability (D82 section 3).
-- 2. It writes one `staff_audit` row per grant, under scope `scope.grant`, action
--    `scope.bootstrap`. Spec 019 US7 AC5: grant administration may not "disappear from the audit",
--    and a bootstrap that skipped the log would be exactly that.
-- 3. Every grant it writes is INERT until the account enrols a second factor
--    (POST /v1/staff/2fa/enrol then /enrol/confirm). D97 section 1 requires enrolment before
--    effect precisely so that this statement cannot create an unprotected privileged account.
--
-- The account must already exist -- sign in once at the admin origin first. If the address is
-- unknown this statement grants nothing and reports zero rows, which is the correct answer and
-- not a failure to work around.

WITH owner_account AS (
    SELECT id FROM account WHERE email = $1
),
every_scope (scope) AS (
    VALUES ('moderation.review'), ('refund.issue'), ('ledger.read'), ('account.suspend'),
           ('appeal.rule'), ('evidence.review'), ('payout.promote'), ('scope.grant'),
           ('handle.release'), ('seller.kind'), ('payee.register')
),
granted AS (
    INSERT INTO account_scope (account_id, scope, granted_by)
    SELECT owner_account.id, every_scope.scope, owner_account.id
    FROM owner_account CROSS JOIN every_scope
    ON CONFLICT (account_id, scope) DO NOTHING
    RETURNING account_id, scope
)
INSERT INTO staff_audit (id, actor_id, scope, action, target_kind, target_id, outcome, detail)
SELECT
    replace(gen_random_uuid()::text, '-', ''),
    granted.account_id,
    'scope.grant',
    'scope.bootstrap',
    'scope',
    granted.scope,
    'allowed',
    jsonb_build_object(
        'granted_to', granted.account_id,
        'granted', true,
        'bootstrap', true,
        'note', 'hand bootstrap: no prior grantor exists (D82 section 4); inert until 2FA enrolment'
    )
FROM granted;
