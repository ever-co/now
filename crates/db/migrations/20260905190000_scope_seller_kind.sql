-- A tenth capability: `seller.kind` -- correcting what a seller IS (D54, D62, D82 section 3).
--
-- Why a capability exists for this at all
--
-- `kind` is write-once. It decides which board a seller may buy rank on (the two are disjoint,
-- D54.1), the badge on every row they appear in, the block ladder they may list (D50.5/D53), the
-- schema.org type in their page's structured data, and the pronoun in its title. One PUT could
-- rewrite all of it, retroactively, over an existing track record -- so the public API refuses the
-- mutation outright, judged against the seller's own declaration AND, for a seller who never
-- wrote a card, against the segment of the first board they ever paid onto.
--
-- A refusal with no correcting path is a dead end, and species are got wrong: a person clicks the
-- wrong radio, an operator lists a bot under a personal handle, a claim lands on the wrong board.
-- This scope is the door -- one that is authenticated, second-factor-gated (D97 section 1), and
-- audited with a reason (D82 section 3), which is what separates a correction from an edit.
--
-- Deliberately NOT implied by `account.suspend` or `moderation.review`. D26 section 3's rule is
-- per capability, "so the person doing moderation is not automatically the person who can move
-- money"; changing what a buyer is told they are buying from is its own authority, and a reviewer
-- who can hold a bio has no business restating a seller's species.
--
-- Widening a CHECK, never narrowing one: every value the previous constraint admitted is still
-- admitted, so no stored row can be invalidated by this migration. The constraint is dropped and
-- re-added under its own name because Postgres named the original automatically
-- (`account_scope_scope_check`) and there is no ALTER that edits a CHECK in place.
--
-- `staff_audit.scope` is deliberately unconstrained (see 20260903100000) and needs nothing here:
-- the audit is history, and a scope must stay recordable after it is retired.

ALTER TABLE account_scope DROP CONSTRAINT IF EXISTS account_scope_scope_check;

ALTER TABLE account_scope ADD CONSTRAINT account_scope_scope_check CHECK (scope IN (
    'moderation.review', 'refund.issue', 'ledger.read', 'account.suspend',
    'appeal.rule', 'evidence.review', 'payout.promote', 'scope.grant',
    'handle.release', 'seller.kind'));

COMMENT ON CONSTRAINT account_scope_scope_check ON account_scope IS
    'The closed capability vocabulary (D82), the database half of `ever_now_auth::scopes::Scope`. '
    'The two are asserted equal by crates/auth/tests/staff_scopes.rs against a live database.';
