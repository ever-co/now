-- SPDX-License-Identifier: Apache-2.0
-- An eleventh capability: `payee.register` -- registering a seller-of-record payee (spec 034
-- FR-028, ruling D120).
--
-- Why a capability exists for this
--
-- A seller-of-record payee is a receiving position that ANY workspace under its entity may attach
-- and route its accounts' earnings to: hosted Ever Ops, paid as seller of record for the providers it
-- sells for. Registering one decides where other people's money may be sent, so it is a staff act,
-- second-factor-gated (D97 section 1) and audited with a reason (D82 section 3) -- and implied by
-- nothing: not `payout.promote` (a trust decision about one seller), not `account.suspend`.
--
-- Widening a CHECK, never narrowing one, exactly as 20260905190000_scope_seller_kind.sql did:
-- every value the previous constraint admitted is still admitted. `staff_audit.scope` stays
-- unconstrained on purpose (see 20260903100000).
ALTER TABLE account_scope DROP CONSTRAINT IF EXISTS account_scope_scope_check;
ALTER TABLE account_scope ADD CONSTRAINT account_scope_scope_check CHECK (scope IN (
    'moderation.review', 'refund.issue', 'ledger.read', 'account.suspend',
    'appeal.rule', 'evidence.review', 'payout.promote', 'scope.grant',
    'handle.release', 'seller.kind', 'payee.register'));
COMMENT ON CONSTRAINT account_scope_scope_check ON account_scope IS
    'The closed capability vocabulary (D82), the database half of `ever_now_auth::scopes::Scope`. '
    'The two are asserted equal by crates/auth/tests/staff_scopes.rs against a live database.';
