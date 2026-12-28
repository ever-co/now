-- SPDX-License-Identifier: Apache-2.0
-- Corrects what 20261031160000 says about the checkout's `ref` (spec 033): the
-- ref IS part of the request's fingerprint. That file's comment says it is not: the same key
-- under another ref, or with the ref dropped, is refused as a different request rather than
-- answered with the first preparation and the second ref silently lost.
--
-- A NEW migration rather than an edit to that one. 20261031160000 has been applied, and
-- `ever_now_db::migrate` checksums every applied migration's whole file, comments included, and
-- refuses to boot when the bytes move (`crates/db/migrations/README.md`); the remedy for a wrong
-- comment is another migration (the precedent is p_ranks' 20260831080000). The column's own
-- comment below is where the rule now lives.

COMMENT ON COLUMN checkout_intent.engagement_ref IS
    'The opaque ref a checkout was opened with (spec 033 FR-009), at most 64 of [A-Za-z0-9-], '
    'copied to the sale''s time.slot_won.engagement_ref: by the booking for a buy-now, and by the '
    'auction close for a bid that won. Never rendered and never authorises anything. Part of the '
    'request''s fingerprint: the same idempotency key under another ref, or without one, is a '
    'different request and is refused, never answered with this row.';
