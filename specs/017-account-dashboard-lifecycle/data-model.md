# Data model — Feature 017

Feature 017 primarily composes owner data. Only export/closure/effect evidence is new persistence owned by
this feature. Names below are logical; implementation must reconcile current tables and owner packages.

## 1. DashboardEnvelope (projection only)

| Field | Type | Rule |
|---|---|---|
| `schema_version` | literal `ever-now-dashboard-v1` | response contract generation |
| `projection_version` | opaque string | changes whenever any included source changes |
| `as_of` | UTC instant | API/database observation instant, not browser time |
| `request_id` | opaque | safe support correlation, not authority |
| `account` | AccountSummary | current principal only |
| `sources` | SourceWatermark[] | owner feature, schema generation, watermark, observed time |
| `attention` | AttentionItem[] | bounded deterministic projection |
| `summaries` | object | bounded listing/positions/sales/purchases/wallet/settings/operator/account-standing summaries |
| `capabilities` | Capability[] | derived from Feature 011 and owner state |
| `degradation` | Degradation[] | source unavailable/stale/ambiguous without false defaults |

Invariants:

- no account id, provider id, e-mail, contact or private reference appears in URLs;
- missing owner data is a typed degradation, never zero/empty unless canonical truth is zero/empty;
- `projection_version` and source watermarks are not authorization; commands revalidate.

## 2. SourceWatermark (projection only)

`owner`, `contract_version`, `watermark`, `observed_at`, `freshness`, and optional safe `reason`.

`freshness` is `current | stale | unavailable | ambiguous`. Browser events may cause a refetch but cannot
advance this value locally.

## 3. AttentionItem (projection only)

`key`, `kind`, `priority`, `owner`, `source_ref`, `source_version`, `occurred_at`, optional `deadline_at`,
`copy_key`, `target`, `capability`, and `dismissible`.

Invariants:

- key is stable for the same canonical obligation and opaque outside the account;
- target is an allowlisted same-origin dashboard location;
- money/security/contract/legal items are never dismissible;
- sort is priority, deadline nulls-last, occurred time, stable key.

## 4. MoneyTruth (projection only)

| Field/dimension | Rule |
|---|---|
| `id`, `kind` | exact Feature 010 public durable identity/kind; Feature 017 creates neither |
| `state` | exact Feature 010 API execution state |
| `provider_outcome` | exact Feature 010 API provider outcome, separate from dispatch and application |
| `application_state` | exact Feature 010 domain/ledger application state |
| `domain_subject_type`, `domain_subject_id` | exact Feature 010 correlation; never a provider locator |
| `amount`, `safe_result_code`, `safe_failure_code` | exact optional Feature 010 values and nullability |
| `action`, `next_check_at`, `authorization_capture_before` | exact Feature 010 continuation/action fields; the hosted URL remains human-only |
| `created_at`, `updated_at`, `terminal_at`, `disclosure` | exact Feature 010 timestamps and frozen disclosure projection |

The schema is the complete pinned Feature 010 `PaymentOperation`, not a subset. Feature 015 fulfilment,
Feature 019 notification, ledger/reconciliation details and human copy remain separately owner-labelled
projections; they are never inserted as Feature 017-authored payment states.

## 5. FieldCapability (projection only)

`field`, `owner`, `value`, `value_version`, `capability`, `lock_reason`, optional `effective_at`,
`policy_version`, exact owner method/path/operation id, optional controlled-seller target, and optional
bounds/options.

`capability` is `editable | read_only | unavailable | soon | reauth_required | approval_required`.
`soon` and `unavailable` cannot produce an executable command.

## 6. ActionCapability (projection only)

Feature 011-owned fields consumed without reinterpretation:

- contract version, manifest digest, `action_id`, registry generation and side-effect/surface class;
- actor, subject, accountable operator, legal buyer, legal seller and funding principal references;
- credential kind/id/version/status, scopes and bound targets;
- amount/period caps and reservations plus policy generation;
- approval identity/status, idempotency namespace/identity and request digest;
- retry/ambiguity class, expiry, revocation/rotation generation and immutable intent;
- Feature 007 reauthentication state and Feature 012 action/package/receipt/retention/challenge context;
- audit identity and safe outcome class.

The dashboard adds only safe label, target and presentation grouping.

At the pinned dependencies, every `authority_write` is `surface_mode=forbidden`,
`state=unavailable`, `reauthentication=blocked_pending_interface`. Missing fields are incompatibility,
not a reason to infer defaults.

## 7. WithdrawalCapability (projection only)

`dependency_status`, `state`, `rail`, `corridor`, `currency`, minimum/maximum minor units, available minor
units, fee policy, KYC status, holds, next action, Feature 010 policy generation and complete Feature 011
capability.

`state` is `unavailable | kyc_required | eligible | reauth_required | approval_required | blocked`.
Until Feature 010 publishes a reciprocal admission contract, `dependency_status` is
`blocked_missing_reciprocal_feature010_contract`, every rail/corridor/amount/policy field is null, and
`state=unavailable`. Absent/unruled rail or corridor yields unavailable, never a default or local operation.

## 8. LifecycleOperation (owned persistence)

One durable row per logical export or closure request.

| Field | Rule |
|---|---|
| `id` | internal ULID; never accepted as authority |
| `account_id` | canonical current account FK, non-cascading |
| `kind` | `export` or `closure` |
| `idempotency_identity` | Feature 011 resolved identity; unique with account/kind |
| `request_digest` | canonical payload digest; mismatch conflicts |
| `policy_id/generation/digest` | immutable at admission |
| `authority_snapshot_ref` | immutable complete Feature 011 authority evidence |
| `legal_context_ref` | immutable Feature 012 applicability/package/receipt/retention evidence |
| `status` | state machine below |
| `requested_at/updated_at/terminal_at` | DB instants |
| `error_class` | fixed non-secret enum, nullable |
| `attempt_version` | compare-and-set worker claim generation |

Export states:

`requested -> assembling -> ready -> expired`

and terminal/interruption edges to `failed` or `cancelled` only where policy permits. Retrying a failed
assembly reuses the same operation and replaces no ready artifact without a new generation.

Closure states:

`requested -> preflight_blocked | cooling_off | admission_closed -> reconciling -> external_cleanup ->
retention_transform -> completed`

Any stage may enter `manual_recovery`; no transition moves backward unless GATE-017-01 explicitly defines
a reversible cooling-off transition before `admission_closed`.

## 9. LifecycleBlocker (owned projection/evidence)

`operation_id`, `owner`, `kind`, opaque `source_ref`, `source_version`, `severity`, `remedy`, `observed_at`,
and `cleared_at`.

Kinds include active listing/auction, held/ambiguous money, unfinished slot, dispute/appeal, negative
balance, KYC/payout, legal hold, credential/agent mandate, external webhook, export requirement and source
unavailable. A source unavailable during preflight is a blocker, not absence of blockers.

## 10. LifecycleEffect (owned persistence)

Journal for external or cross-owner side effects:

`operation_id`, `stage`, `owner`, `effect_kind`, `effect_key`, `request_digest`, `state`, `attempt_count`,
`lease_owner`, `lease_until`, `dispatched_at`, `provider_ack_at`, `confirmed_at`, `last_error_class`,
`next_attempt_at`, and safe receipt digest/reference.

`state` is `pending | leased | dispatched | acknowledged | confirmed | failed_retryable |
failed_terminal | ambiguous | manual_recovery`.

Invariants:

- unique `(operation_id, effect_key)`;
- dispatch never repeats solely because acknowledgement was lost;
- ambiguous requires reconciliation, never automatic “not sent”;
- receipts contain no raw provider credential, KYC document or download secret.

## 11. ExportArtifact (owned persistence)

`operation_id`, `generation`, object reference (private/internal), `manifest_digest`, total bytes, created,
expires, revoked, status and deletion confirmation.

The browser receives no storage URL. Download is proxied or exchanged via a one-time server-held
capability after current-session + ruled reauthentication. Object cleanup ambiguity is journaled as a
LifecycleEffect.

## 12. ExportManifest (artifact contract)

`format_version`, policy identity, account pseudonymous reference, generated time, snapshot watermarks,
files (`path`, media type, row count, bytes, SHA-256), included categories, omitted categories with reason,
retained-not-exported categories and generator exact SHA.

Paths are normalized relative POSIX paths with no traversal, duplicates or case-fold collision.

## 13. Operator projection

Feature 011 owns agent credentials/mandates/actions. Dashboard projection includes opaque credential
fingerprint; actor, subject, accountable/legal/funding principals; credential status/version; scopes;
target bindings; amount/period caps/reservations; approval threshold; policy/status/generation; last-used
time; and bounded activity cursor. Secrets and raw API keys never appear. Feature 017 cannot issue,
rotate, revoke, approve or change policy until Feature 007/011 publish the reciprocal reauthentication
admission interface.

## 14. AppealEvidenceLinkProjection (Feature 015-owned)

The dashboard may project only the D87-compatible owner shape: evidence receipt id, appeal id, free-text
summary, `url_as_given[]`, server `submitted_at`, `verification_state=unverified_seller_assertion`, privacy
class, retention gate and safe status. It never dereferences, snapshots, hashes or claims to verify link
content.

Invariants:

- no file name, storage/object reference, URL to the bytes, content digest, scan status or binary exists;
  Feature 027 evidence files (D109) appear only as
  `{upload_id, kind, byte_length, verification_state=unverified_seller_assertion}`, and their bytes are
  read only through Feature 027's audited routes;
- each URL is rendered as unverified and exactly as submitted, subject only to safe output escaping;
- staff review/retention follows the Feature 015/011/012 gates and never changes money;
- the current pre-D87 Feature 015 contract is incompatible, so the projection/action is unavailable.

## 15. RetiredHandleProjection (Features 018/011-owned)

Private account composition may carry `standing`, `public_profile_status`, `sitemap_included`,
`release_capability`, and `reissue_inheritance`. Public projection never carries the private standing
reason.

- `reserved_or_unclaimed` maps to non-oracular `404`;
- `retired` maps to reason-free `410`, `sitemap_included=false`, and `noindex`;
- `release_capability` projects the pinned committed Feature 011 contract's exact
  `identity.handle.release_retired@1`/`staff.handle_retired.release` identifiers as unavailable until
  Feature 007 publishes the reciprocal port and approved reauthentication; Feature 017 defines no endpoint
  or writer, suspension authority cannot substitute and no timer transition exists;
- reissue creates a fresh identity binding and `reissue_inheritance` is the closed all-false set for
  identity, history, feedback, rank, sales, private refs, source watermarks and caches.

## 16. Index requirements

- lifecycle operation: unique account/kind/idempotency plus account/status/created cursor;
- lifecycle effect: unique operation/effect key plus state/next-attempt lease scan;
- blocker: operation/owner/kind/source unique and uncleared scan;
- export artifact: operation/generation unique and expiry cleanup scan;
- owner-store collection queries: leading current account/handle plus stable time/id cursor.
- retired-handle reads/releases: owner-feature indexes only; no Feature 017 release table, timer or writer.

Every index is validated against actual query plans at the target corpus. Feature 017 does not add indexes
to another feature's table outside that owner's reviewed migration.

## 17. Retention and deletion

No numeric duration is specified here. Feature 012/counsel supplies lawful retention/hold authority;
GATE-017-02/05 may map its ruled classes into export/lifecycle behavior, while Features 010/015/019 own
their record classifications. Missing policy blocks cleanup. D87 means Ever Now retains appeal free text,
URL-as-given and submission time—not linked bytes—and promises no invented independent purge deadline
for them. Dispute evidence *files* have the ruled purge 180 days after resolution and a retention hold
that closure respects (D109).
Required financial/audit facts retain pseudonymous stable correlation; credentials, contact and export
artifacts follow the narrowest lawful retention. Database deletion is not proof of provider/object
deletion; confirmation evidence is separate.
