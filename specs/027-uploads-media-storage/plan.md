# Implementation Plan: Uploads and media storage

**Spec**: [spec.md](spec.md)

**Input**: D109, D107, D112 and the rulings cited in the spec header.

**Approval gate**: This is a design package, not permission to build. **Every design choice below is a
PROPOSAL** and waits on GATE-027-01. No migration, route, secret or UI
control lands before that approval. The evidence-file route additionally waits on
GATE-027-03 (resolution), and every kind that is not disarmed waits on GATE-027-02 (scanner).

## Summary

Add one uploads plugin that owns every stored user file. It admits a file only after a size check, a
sniffed kind and a disarm step (images re-encoded, text strictly validated); seals evidence files and
chat attachments with a per-file data key wrapped under `EVER_NOW_UPLOADS_KEK`; stores ciphertext in the
configured bucket under `u/`; and purges on a schedule by deleting both the object and the
wrapped key, with an append-only receipt. Other features hold upload ids by value. The avatar keeps its
public, unsealed lane and its per-handle key `avatars/{handle}`, and gains the disarm step. Nothing is
stored for voice.

## Technical context

**Language**: pinned Rust workspace (axum, sqlx, tokio); TypeScript web and admin apps; Playwright.

**Existing crates touched**: `crates/contracts/storage` (v2: `delete`, sealed-envelope policy),
`crates/plugins/storage-fs`, `crates/plugins/storage-s3`, `crates/api` (`avatars.rs`, `staff_ops.rs`,
`lib.rs`, `main.rs`, `plugins.rs`), `crates/worker`, `crates/plugins/moderation-ai` (reads
`p_moderation.appeal.ruled_at` for the resolution proposal; no schema change there).

**New crates (PROPOSAL)**: `crates/contracts/uploads` (`ever-now-uploads-api`: the upload id, surface,
receipt and the port other features call), `crates/contracts/scan` (`ever-now-scan-api`: the verdict
contract, no implementation), `crates/plugins/uploads` (`ever-now-plugin-uploads`, schema `p_uploads`).

**Third-party code**: `chacha20poly1305` is already a workspace dependency (`crates/auth`). Image
decode and encode need codecs; candidates must be MIT or Apache-2.0 and pass `cargo deny`
(AGENTS.md §3). The licence is read from each crate's own
manifest.

**Storage**: Postgres schema `p_uploads` (three tables below); objects in the configured `ObjectStore`.

**Testing**: real Postgres only; red-green with a control for every absence claim (AGENTS.md §5).

## Constitution check

| Rule | How this plan meets it |
|---|---|
| Everything is a plugin; plugins never depend on each other | Uploads is a plugin; fulfilment, moderation and assistant meet it through `ever-now-uploads-api` and ids by value. |
| Licences | No GPL scanner is linked or shipped. The scan contract ships empty (spec FR-009). Codecs must be MIT/Apache-2.0 under `cargo deny`. |
| Performance, the 98 gate | Upload controls and scripts appear only on signed-in pages that need them; public page classes gain zero bytes (spec FR-037, FR-038). |
| Every page live (D64) | Upload receipts and purge states patch on the signed-in page over the existing stream; with the stream down the page shows "as of". |
| Money | No money path is touched. Appeal outcomes stay `Effects::none()` (D76, D97 §2). |
| Self-host | No KEK, no storage, no scanner: the stack boots and sealed surfaces refuse with a typed reason (spec FR-036). |
| Spec first | This package; approval gate above. |

## Data model (PROPOSAL)

### `p_uploads.upload`

| Column | Type | Notes |
|---|---|---|
| `id` | `TEXT PRIMARY KEY` | ULID, server-minted |
| `surface` | `TEXT NOT NULL` | `CHECK (surface IN ('appeal_evidence', 'chat_attachment', 'avatar'))`; `buyer_evidence` is **not** in the check until GATE-027-04 is ruled and specified |
| `subject_ref` | `TEXT` | server-built (`appeal:<id>`, `conversation:<id>`, `profile:<handle>`); null until attached. The avatar write sets it and `attached_at` in its own transaction, so an avatar is never an unattached upload |
| `account_id` | `TEXT NOT NULL` | the uploader, by value |
| `kind` | `TEXT NOT NULL` | `image/png`, `image/jpeg`, `image/webp`, `text/plain; charset=utf-8` |
| `admission` | `TEXT NOT NULL` | `image_re_encoded` or `utf8_validated`; a scanner verdict column arrives only with a ruled scanner |
| `byte_length` | `BIGINT NOT NULL` | of the admitted plaintext |
| `sha256` | `TEXT` | of the admitted plaintext; cleared at purge |
| `sealed` | `BOOLEAN NOT NULL` | `CHECK (sealed = (surface <> 'avatar'))` |
| `object_key` | `TEXT NOT NULL` | `u/<surface>/<id>` for sealed surfaces; `avatars/<handle>` for the avatar, overwritten in place (spec FR-004, FR-014); never returned by any API |
| `created_at`, `attached_at`, `hidden_at`, `purged_at` | `TIMESTAMPTZ` | database time |
| `retention_hold` | `TEXT` | `CHECK (retention_hold IS NULL OR retention_hold = 'evidence')` |
| `purge_after` | `TIMESTAMPTZ` | set only by the resolution stamp (GATE-027-03) |

Constraints: `CHECK ((retention_hold IS NOT NULL) = (surface = 'appeal_evidence' AND attached_at IS NOT
NULL))`, so the hold is set by the attach transaction and never at upload, and no other surface holds
(spec FR-020, FR-020a); `UNIQUE (object_key) WHERE purged_at IS NULL`, so one live row names each key,
which is what keeps a purge of an avatar row from deleting a later replacement's bytes; a partial index
on due rows (`purged_at IS NULL AND (purge_after IS NOT NULL OR hidden_at IS NOT NULL OR attached_at IS
NULL)`) for the purge job, which takes an unattached row only once `created_at` is 24 hours old; a
partial unique count guard per appeal enforced under the appeal row lock.

### `p_uploads.upload_key`

`upload_id TEXT PRIMARY KEY`, `kek_version SMALLINT NOT NULL`, `wrapped_key BYTEA NOT NULL`,
`created_at`. Deleting this row is the crypto-shred. No other table holds key material.

### `p_uploads.purge_receipt`

Append-only (a `BEFORE UPDATE OR DELETE` trigger raises, as the ledger tables do): `upload_id`,
`surface`, `subject_ref`, `rule` (`purge_after_reached | hidden | unattached_expired | account_closed`),
`object_deleted_at`, `key_destroyed_at`, `job_run_id`, `recorded_at`. No content, no digest.

### Sealed envelope

`EVERSEAL` (8 bytes) · version `0x01` · 24-byte nonce · ciphertext with tag. AEAD
XChaCha20-Poly1305 with associated data `upload_id || surface`. The data key is 32 random bytes; the
wrapped key is the same AEAD under the KEK with associated data `upload_id || kek_version`. Storage
contract v2's sealed policy admits only bytes that start with the header and fit the cap.

## Flows (PROPOSAL)

1. **Upload.** Route applies the body limit → session check (surface rules) → quota check (UTC day) →
   size → sniff → disarm → (scan contract, when a scanner is ruled) → seal if the surface is sealed →
   `ObjectStore::put` → insert `upload` and `upload_key` in one transaction → receipt. On a **sealed**
   surface, a store write that succeeds before a failed insert leaves an orphan object with no row; it
   is ciphertext with no key and is **not** swept (spec FR-031). That is not true of the avatar, which is
   plaintext: its write first locks the handle's live (not purged) avatar row, or inserts it, then
   `ObjectStore::put` to `avatars/<handle>`, then updates the row, clearing `hidden_at` if a removal
   had set it. A purge that claimed the row first finishes before the write starts; one that did not
   skips the locked row. A failed update leaves the new plaintext picture at that key in place of the
   old one, as today's lane does; it creates no second object. The receipt never carries the object key.
2. **Attach.** The owning feature submits upload ids; the uploads port checks, under the subject's lock,
   that each id belongs to the caller, the surface and no other subject, and is neither hidden nor
   purged; it sets `subject_ref` and `attached_at`, and for `appeal_evidence` also
   `retention_hold = 'evidence'` in the same transaction (spec FR-020). Count caps are enforced here.
   Appeal evidence attaches only while the appeal is open. Attach locks the upload row, as the purge job
   does, so an upload at the end of its 24-hour window ends attached and held, or purged, never both
   (spec FR-020a).
3. **Read.** Staff evidence read: `require_scope(EvidenceReview)` → audit in the same transaction →
   fetch object → unseal → serve with the headers in spec FR-022. Chat attachment read: the uploader's
   session, inside their conversation. Avatar read: unchanged public route.
4. **Hide.** Conversation delete, account closure or a user removal sets `hidden_at` in the caller's
   transaction, **except** where `retention_hold = 'evidence'` (spec FR-021, FR-035).
5. **Resolution stamp.** When GATE-027-03 is answered, the ruling path (today
   `crates/api/src/staff_ops.rs` over `p_moderation.appeal`) calls the uploads port to set
   `purge_after` for every file of that appeal. Until then no code sets it.
6. **Purge.** Worker job, every 15 minutes: claim due rows with `FOR UPDATE SKIP LOCKED` in bounded
   batches, re-checking that each row is still due under the lock (an unattached row is due 24 hours
   after `created_at` on both sealed surfaces, rule `unattached_expired`) → `ObjectStore::delete`
   (absence is success) → delete `upload_key` → set `purged_at`, clear `sha256` → insert `purge_receipt`, one transaction per row after the delete. A crash between the
   delete and the transaction re-runs safely.
7. **KEK rotation.** Re-wrap `upload_key` rows under the new version in batches; objects untouched.

## Configuration

| Variable | Default | Effect |
|---|---|---|
| `EVER_NOW_UPLOADS_KEK` | unset | base64 of exactly 32 bytes. Unset: sealed surfaces refuse. Malformed: API and worker refuse to boot. Logged only as an 8-hex fingerprint. |
| `EVER_NOW_UPLOADS_KEK_VERSION` | `1` | stored beside each wrapped key |
| `EVER_NOW_UPLOADS_ENABLED` | unset | the plugin's switch; off ships zero bytes |
| `EVER_NOW_STORAGE_S3_*`, `EVER_NOW_STORAGE_DIR` | unchanged | the existing provider selection in `crates/api/src/main.rs` |

## Routes (PROPOSAL; names final at build)

- `POST /v1/my/appeals/{appeal_id}/evidence-files` — seller, console session, raw image body; receipt.
  Mounted only after GATE-027-01, -02 (for which kinds) and -03.
- Evidence submission (spec 015 `appeal.evidence_submit@1`) gains optional `upload_ids`.
- `GET /v1/staff/appeals/{appeal_id}/evidence-files/{upload_id}` — `EvidenceReview`, audited.
- Chat attachment routes belong to spec 021 and call the same port.
- `PUT /v1/my/avatar` — unchanged path and unchanged object key `avatars/{handle}`; gains the disarm step
  and an uploads row.
- No route anywhere accepts a buyer evidence file.

## Build order (every step waits on GATE-027-01)

| Order | Work | Notes |
|---|---|---|
| 1 | A KEK secret per environment; a private bucket | Set up by the operator; no Ever Now code |
| 2 | Storage contract v2 (`delete`, sealed-envelope policy) on fs and S3 | Text is always sealed, so the store never holds plaintext text |
| 3 | `ever-now-scan-api`, `ever-now-uploads-api`, uploads plugin, migration, KEK boot check | Take a database backup before the first deploy of the migration |
| 4 | Disarm (images, text) | Codec licences checked under `cargo deny` |
| 4 | Purge job, receipt, overdue metric and alert | |
| 5 | Avatar disarm on upload | **No re-disarm of existing avatars and no orphan sweep** (spec FR-031) |
| 6 | Seller evidence-file routes and receipts | Also waits on GATE-027-02/-03 and a seller appeal filing surface |
| 7 | Staff evidence read; resolution stamp | The stamp waits on GATE-027-03 |
| 8 | Boundary guards (evidence never in the gateway, MCP, logs or streams) | Known-dirty controls |
| 9+ | Chat attachments (spec 021) | Waits on spec 021's approval and gates |

Buyer evidence has no row in this table. It gets one when GATE-027-04 is ruled and specified.

## Verification plan

- Unit and property tests for the envelope, wrap and unwrap, KEK parsing (31, 32, 33 bytes, bad base64)
  and the fingerprint.
- Real-Postgres integration tests for every SC in the spec, each with its control.
- A crypto-shred test that copies an object before purge, purges, and proves the copy cannot be opened.
- A log-scan test that plants a known KEK and proves the scanner finds it (control), then proves a real
  boot log does not contain it.
- Self-host: `docker compose --profile app up` with no KEK, storage or scanner; the typed refusal.
- Disabled plugin: signed-in page bytes contain no upload control; enabled control.
- After a deploy: the KEK fingerprint in the boot log matches the operator's record, and one sealed upload
  and one purge succeed on a test environment.

## Risks

- **Crypto-shred is bounded by the longest database backup retention** (spec §8).
- **A bucket backup that never deletes keeps removed avatars**, which are public pictures stored unsealed
  (spec §9, GATE-027-07).
- **KEK loss is permanent evidence loss.** The operator keeps an escrow copy.
- **The build waits on approval**, and the evidence route also on GATE-027-02/-03 and on D76
  being in force.
