# Feature 027: Uploads and media storage

**Status**: **Draft — awaiting approval.** Reconciled against the filed rulings D103–D112,
chiefly D109 (uploads are allowed), D107 (chats kept until deleted, zero retention) and D112. This
document is a design. The one upload that exists today, the avatar, is described in §3.

**Input**: D109 (four upload surfaces; 180-day evidence purge; amends D87, D8 §4 and D78 §6);
D107 (chat retention; the backup-rotation constraint); D112 (legal drafts now, served pages once built);
D105 (assistant is sign-in only); D108 (assistant changes need a server-built preview and Confirm);
D76, D78, D82, D85 (b).1/(b).5, D87 (links stay unverified), D97 §2 (no appeal moves money); spec 012
FR-052/FR-053 (audited destruction); the licence rule (AGENTS.md §3; constitution II).

## 1. Labels used in this document

Every statement that is not plain description carries one of these labels, so an approver can see
which sentences are law and which are asks.

| Label | Meaning |
|---|---|
| **RULED (Dn)** | The ruling, cited by number and filed path. Not reopened here. |
| **READING (Dn)** | A reading the filed ruling itself marks *(reading)*. It stands until a ruling says otherwise. |
| **PROPOSAL** | An engineering choice this spec puts up for approval. Nothing labelled PROPOSAL is built before approval. |
| **OPEN** | A question on the open-questions list or left open by a filed ruling. Built fail-closed; never written as decided. |
| **FACT** | Verified in code. |

## 2. What D109 rules, and what it leaves open

**RULED (D109 items 1–7).** Uploads are allowed on four surfaces and only those:

1. voice messages in the assistant chat, transcribed through a zero-retention speech-to-text model,
   with the audio *"not kept after transcription"*;
2. file attachments in the assistant chat, which the model reads;
3. dispute evidence files, **from buyers and from sellers**, *"in disputes and no-show claims"*;
4. profile media, uploaded directly and through the assistant.

Every upload surface gets private storage, virus scanning and type/size limits as engineering defaults
(item 7). Evidence files are purged automatically 180 days after the dispute is resolved (item 6).

**READING (D109 item 6).** A user's own delete, account deletion included, does not remove an
evidence file before its purge date.

**READING (D109 item 4).** Links are not withdrawn. Free text and links stay available beside files,
and D87's link rules still stand: record the URL as given with its timestamp, never present it as
verified.

**RULED (D109 Amends).** Appeal text, links and the appeal record keep D78 §6's interim rule
(retained for the life of the dispute record, no separate purge promised). Only **files** get the
180-day purge.

**OPEN (D109 "What this does NOT decide").**

- **What "resolution" means** for the 180-day clock, and what happens to evidence on an appeal that is
  never decided.
- **Where a buyer's evidence goes in.** Under D76 a refusal is one step with no staff and the appeal is
  the seller's. No ruling defines a buyer evidence step or a no-show claim flow, and spec 015's
  OWN015-002 keeps no-show consequences open.
- **The virus scanner.** Any scanner must meet the licence rule (constitution II) and is named as a
  sub-processor if a third party runs it.
- **Whether new profile pictures wait for a moderation screen.**
- **"Profile media" beyond the avatar** (a banner, a gallery).
- **How long chat attachments and profile media are kept.** D107 reads an attached file as part of its
  chat, so it goes no later than the chat. Whether it may go sooner is not ruled.
- **Whether uploads reach the seller–buyer relay (D86).** The relay takes no uploads until ruled.
- **An evidence file copied into a chargeback evidence pack**: which retention governs the copy.
- **Voice consent, supported locales and the speech-to-text model.**
- **How an operator's backups treat uploaded files** (§9).
- **Legal review of holding evidence files** (D109 item 8).

## 3. What exists today

**FACT (code).**

- `crates/contracts/storage` (`ever-now-storage-api`) defines `ObjectStore` with `put` and `get` only.
  `put` takes a `MediaPolicy`, sniffs PNG, JPEG and WebP from the magic bytes and
  ignores the declared content type. `ObjectKey` refuses traversal shapes.
- Two providers: `crates/plugins/storage-fs` (selected by `EVER_NOW_STORAGE_DIR`) and
  `crates/plugins/storage-s3` (selected by `EVER_NOW_STORAGE_S3_BUCKET`), chosen in `crates/api/src/main.rs`.
- `PUT /v1/my/avatar` (`crates/api/src/avatars.rs`) takes raw image bytes from a
  console session only, caps them at 512 KB (`AVATAR_POLICY`, body limit applied by axum before the
  handler), and overwrites the object `avatars/{handle}`. `GET /v1/avatars/{handle}` serves it publicly, with a
  constant content type from the sniffed kind; the profile row, not the store, decides whether a picture
  exists.
- The appeal record is `p_moderation.appeal` in `crates/plugins/moderation-ai`
  (`migrations/20260903170000_appeal.sql`): seller statement plus a JSON array of links as submitted,
  states `open | upheld | declined`, and `ruled_at`. D76 is not in force yet
  (`REFUSAL_REFUND_IS_AUTOMATIC` is `false` in `crates/plugins/auction/src/engine.rs`), so there is no
  page to file an appeal from. The staff desk reads evidence only behind `Scope::EvidenceReview`
  (`crates/api/src/staff_ops.rs`), separate from `Scope::AppealRule` (D82).
- `docker-compose.yml` sets no storage variable, so a self-hosted stack answers `503` on the avatar
  routes and boots normally.

**Operator requirement.** The operator must back up the bucket and the database, and must know how long
each backup keeps a deleted object. A backup copy that never deletes keeps a purged file, which is why
this design seals private files (§8).

## 4. The surfaces

| Surface | Who uploads | Status in this spec | Blocked on |
|---|---|---|---|
| Seller appeal evidence files | The legal seller, on their own appeal | Specified first | Approval of this spec; the "resolution" question; the scanner question; a seller appeal filing surface (D76 in force) |
| Buyer dispute or no-show evidence files | The buyer | **BLOCKED** — no flow exists to attach them to | A ruling that defines a buyer evidence step or a no-show claim flow, then its spec |
| Assistant chat attachments | A signed-in user (D105) | Storage and purge specified here; the chat surface is spec 021's | Approval of this spec and of spec 021; OG021-03 (history) for anything kept past the session |
| Voice messages | A signed-in user (D105) | **Nothing is stored.** Audio never enters this store | A new voice feature spec with its own protocol revision (spec 021 FR087; D109 constraint 4) |
| Profile media: the avatar | The seller, console session | Exists; this spec adds disarm and the scan seam | Approval; the scanner question; the profile-picture screening question |
| Profile media beyond the avatar | — | Not built | The "profile media" question |

**RULED (D109 item 4).** Buyers are ruled in. "Seller only" is not a choice this spec makes. The buyer
path is recorded as blocked because the flow it would attach to does not exist.

## 5. User scenarios

### US1 — A seller attaches files to their appeal (P1)

A seller whose sale was refused files an appeal and adds screenshots beside their statement and links.

**Independent test**: with a filed appeal, a console session uploads an image, the evidence record
names the upload by id, the stored object is ciphertext, and a staff session with `evidence.review`
sees the re-encoded image while a session with `appeal.rule` alone sees neither the image nor its
existence.

1. **Given** an open appeal and a console session of its legal seller, **when** the seller uploads a
   PNG, JPEG or WebP image within the limits, **then** the server re-encodes it, seals it, stores it
   and returns a receipt with an opaque upload id, the admitted kind and the stored byte length; the
   seller never receives or supplies a storage location.
2. **Given** that receipt, **when** the seller submits evidence naming the upload id, **then** the
   evidence record carries the id by value, the file is marked `unverified` like every link, and the
   refund, provider and ledger state are unchanged (D76, D78 §3, D97 §2).
3. **Given** a PDF, an SVG, a text file or any kind this spec does not admit, **when** it is uploaded,
   **then** it is refused with a sentence naming what is accepted (§7), and nothing is stored.
4. **Given** an API key, a delegated credential or an agent session, **when** it attempts a file
   upload to appeal evidence, **then** it is refused (PROPOSAL: files are console-session only; text
   and links keep spec 015 FR077's credential rules).
5. **Given** a submission naming an upload id that belongs to another account, another appeal, another
   surface, or a hidden or purged upload, **when** it is submitted, **then** it is refused as if the id
   did not exist.
6. **Given** a client-supplied storage key, bucket, URL, presigned URL, base64 body or encrypted
   payload in the evidence submission, **when** it is submitted, **then** the request fails validation
   before any write.
7. **Given** an evidence upload that no submitted evidence record names within 24 hours of its upload,
   **when** the purge job runs, **then** it is purged with rule `unattached_expired`: it never carried a
   retention hold, because it never became evidence (FR-020a). A control upload on the same appeal,
   submitted inside its window, carries the hold and survives the same run.

### US2 — Staff review evidence files without widening access (P1)

1. **Given** `staff.seller_evidence.review` (`Scope::EvidenceReview`), **when** staff open the evidence,
   **then** each image is served through an authenticated, `private, no-store` route, labelled an
   unverified seller assertion, and every read is audited with the scope grant and target.
2. **Given** `appeal.rule` without evidence review, **when** staff read the appeal, **then** no file,
   count or thumbnail is disclosed (D82).
3. **Given** any staff read, **then** the file never moves money and never enters the moderation screen
   (D85 (b).5).

### US3 — Evidence files are purged on time, and the purge is proven (P1)

1. **Given** an evidence file whose `purge_after` has passed, **when** the purge job runs, **then** the
   object is deleted from the store, the file's data key is destroyed, and an audit receipt records
   what was destroyed, when, and under which rule, without any file content or content digest.
2. **Given** a control file on the same appeal still inside its period, **when** the same job runs,
   **then** it is untouched and still readable by an authorized staff session.
3. **Given** a backup or mirror copy of a purged object, **when** anyone holds it after the purge,
   **then** it is ciphertext whose data key no longer exists in the live database; the key leaves the
   database backups as they age out (§8, §9).
4. **Given** an appeal whose resolution event has not happened, or an appeal the answer on
   undecided appeals does not yet cover, **then** its files carry no `purge_after` and no purge is
   promised to anyone; the evidence-file route does not mount until that question is answered.

### US4 — The avatar is re-encoded on upload (P2)

1. **Given** an avatar upload, **when** it is accepted, **then** the stored bytes are a fresh encode of
   the decoded pixels with no metadata (EXIF, ICC comments, text chunks) and no trailing data, and the
   public read serves only those bytes.
2. **Given** an image that fails to decode, is larger than its pixel limit, or is animated, **when** it
   is uploaded, **then** it is refused and the existing picture is unchanged.
3. **Given** the avatars already stored before this change, **then** they are not rewritten; see FR-031.

### US5 — Chat attachments live and die with their chat (P2, storage half only)

1. **Given** a signed-in user, **when** they attach an admitted file to an assistant message, **then**
   the file is sealed and stored as an upload with surface `chat_attachment` and a subject naming the
   conversation.
2. **Given** a conversation delete, **then** its attachments are hidden at once and purged no later
   than the conversation's own purge (D107 item 2 and its reading on attachments).
3. **Given** an attachment uploaded but never sent in a message, **then** it is purged after 24 hours
   (PROPOSAL).

### US6 — Deleting an account cannot remove evidence early (P1)

1. **Given** an account with evidence files inside their period, **when** the account is closed, **then**
   the evidence files stay, sealed and staff-readable under D82, until `purge_after`, and closure reports
   them as retained under a retention hold rather than promising their deletion (READING, D109 item 6).
2. **Given** the same account's chat attachments, **when** the account is closed, **then** they are
   hidden at once and purged by the same job (D107 item 1 reading on account closure).
3. **Given** the same account's avatar, **when** the account is closed, **then** it stops being served
   at once with the public profile (the profile row, not the store, decides whether a picture is
   served), and, where the avatar has an uploads row, the same job deletes the live object
   `avatars/{handle}` (PROPOSAL; how long profile media is kept is OPEN, and spec 017's closure stages
   are themselves unruled).
   Closure removes the live object only; copies in an operator's backups age out with those backups.

### US7 — A self-hosted stack boots without any of this (P1)

1. **Given** `docker compose up` with no `EVER_NOW_UPLOADS_KEK`, no storage variable and no scanner,
   **then** the API and worker boot, sealed upload surfaces answer a typed "uploads are not configured on
   this deployment" refusal, the avatar routes keep today's `503`, and no page ships upload controls.
2. **Given** `EVER_NOW_UPLOADS_KEK` set to anything that is not exactly 32 bytes after decoding, **then** the
   API and worker refuse to boot with a message naming the variable, and log only a key fingerprint,
   never the key.

## 6. Requirements

### Ownership and shape

- **FR-001** (PROPOSAL): One plugin, `crates/plugins/uploads` with schema `p_uploads`, owns every stored
  user file on every surface. Each upload row records `id`, `surface`, `subject_ref`, `account_id`,
  `kind`, `byte_length`, `sha256` of the admitted plaintext, `admission` (how it was checked),
  `sealed`, `created_at`, `attached_at`, `hidden_at`, `purge_after`, `retention_hold` and `purged_at`.
- **FR-002** (PROPOSAL): Other features link to an upload **by value**: an evidence record, a chat
  message or a profile row stores the upload id as a string. There is no cross-plugin foreign key, no
  separate appeal-evidence plugin, and no file table in `p_fulfilment` or `p_moderation` (AGENTS.md §2:
  plugins never depend on each other).
- **FR-003** (PROPOSAL): `subject_ref` is an opaque, server-built string (`appeal:<id>`,
  `conversation:<id>`, `profile:<handle>`). A caller never supplies it.
- **FR-004**: No request on any surface accepts a storage key, bucket name, URL, presigned URL, base64
  body or encrypted payload from a client. Object keys are built by the server, never from a filename
  (PROPOSAL, inside the configured bucket): a sealed upload's key is
  `u/<surface>/<upload-id>`, built from the upload id only, with no user-derived segment; the avatar
  keeps today's key, `avatars/{handle}`, built from the account's claimed handle (checked by
  `is_claimable_handle` and `ObjectKey`, as `crates/api/src/avatars.rs` does today) and overwritten in
  place on every replacement, so a replaced picture leaves no second object.

### Admission, disarm and the scan seam

- **FR-005** (RULED D109 item 7, limits PROPOSAL): Every surface has a kind list, a byte cap and a count
  cap, stated in §7. Size is checked before the bytes are examined; the kind is sniffed from the bytes;
  the declared content type is never an input.
- **FR-006** (PROPOSAL): Images are **disarmed**: decoded, bounded in pixel dimensions, stripped of every
  metadata chunk and re-encoded, so the stored bytes are the encoder's output and never the uploader's.
  Animated images are refused.
- **FR-007** (PROPOSAL): UTF-8 text, where a surface admits it, is validated as strict UTF-8 with no NUL
  and no byte-order mark, and stored as the validated bytes.
- **FR-008** (OPEN, fail-closed): Whether disarm (FR-006, FR-007) satisfies D109 item 7's "virus
  scanning" for those kinds is the scanner question. Until it is ruled, **every kind that cannot be
  disarmed, PDF included, is refused on every surface.**
- **FR-009** (PROPOSAL): Scanning sits behind a contract, `crates/contracts/scan`
  (`ever-now-scan-api`), with verdicts `clean | infected | unscannable | unavailable`. An upload is
  admitted only on `clean`; every other verdict refuses it, and `unavailable` never fails open. The
  contract ships with **no scanner implementation**. Any scanner is a plugin behind it, subject to the
  licence rule; choosing one is a ruling (D109 constraint 3).
- **FR-010**: No document, page, copy or API response claims that a file was virus-scanned while no
  scanner exists. A receipt says how the file was admitted (`image_re_encoded`, `utf8_validated`), not
  that it is safe.
- **FR-011** (D85 (b).5; D109 engineering default): Evidence files from either party never enter the
  moderation screen. Whether profile media is screened before publication is OPEN (GATE-027-05).

### Sealed store

- **FR-012** (PROPOSAL): Evidence files and chat attachments are **sealed**: each upload gets a fresh
  random 256-bit data key; the file is encrypted with an AEAD (`chacha20poly1305`, already a workspace
  dependency) with the upload id as associated data; the data key is wrapped under the key-encryption
  key `EVER_NOW_UPLOADS_KEK` and stored in its own row, `p_uploads.upload_key`, separate from the upload row.
- **FR-013** (PROPOSAL): Purging a sealed upload deletes the object **and** deletes its `upload_key`
  row in the same job pass. Destroying the wrapped key is what makes every other copy of the ciphertext
  unreadable (crypto-shred).
- **FR-014** (PROPOSAL): Avatars stay **unsealed and public**, reached only through
  `GET /v1/avatars/{handle}`. For a public picture, "private storage" means the bucket itself is not
  publicly addressable (READING, D109 constraint 5). A handle has at most one live avatar upload row,
  naming `avatars/{handle}` (FR-004). A replacement overwrites that object and updates that row, holding
  the row's lock from before the store write, so the purge job never deletes bytes that a replacement
  wrote after the job looked.
- **FR-015**: The API and worker validate `EVER_NOW_UPLOADS_KEK` at boot when it is set: it must decode
  (base64) to exactly 32 bytes, or the process refuses to start naming the variable. The only thing
  logged about it is a fingerprint (the first 8 hex characters of SHA-256 over the key bytes). When it
  is unset, sealed surfaces are disabled with a typed refusal and the process boots (US7).
- **FR-016** (PROPOSAL): A KEK rotation re-wraps data keys only; ciphertext objects are not rewritten.
  The KEK version is stored beside each wrapped key.

### Evidence files

- **FR-017** (RULED D109 item 4): Buyers and sellers may upload evidence. **Seller appeal evidence is
  specified first.** Buyer evidence is **BLOCKED** (§4); no route, field or control for it ships until
  its flow is ruled and specified.
- **FR-018** (PROPOSAL): Seller evidence files are uploaded by the appeal's legal seller from a console
  session only, while the appeal is open, images only at launch, at most 5 MB each and at most 10 per
  appeal across all submissions. An eleventh file, including one from a concurrent write that loses
  the race, fails atomically with a stable `appeal_evidence_file_limit_reached` and no partial record.
- **FR-019** (RULED D109 item 4 reading; D87): Text and links stay available beside files, keep D87's
  rules, and keep D78 §6's interim retention (`dispute_lifetime_pending_q4`). Their retention stays
  bracketed until the answers that open question.
- **FR-020** (RULED D109 item 6, start event OPEN): Every evidence file carries
  `retention_hold = evidence` and `purge_after = <resolution> + 180 days`. PROPOSAL (FR-020a): an
  evidence file is an upload that a submitted evidence record names, and the hold is set in the attach
  transaction, never at upload. PROPOSAL: the resolution is the staff ruling
  (`p_moderation.appeal.ruled_at`). **OPEN**: what resolves an appeal nobody decides. Until the answers both, `purge_after` is null for every evidence file and the
  evidence-file route stays unmounted, so no file is ever held under a purge promise the system cannot
  compute.
- **FR-020a** (PROPOSAL, awaiting a decision under GATE-027-01; the same window as FR-025): An evidence
  upload that no submitted evidence record names within 24 hours of its upload is purged with rule
  `unattached_expired`. Until it is attached it carries **no** retention hold, so FR-021 does not keep
  it. A file the seller never submitted was never evidence, and a hold on it would have no end date:
  D109 item 6 rules a purge for evidence files only, and under D112 engineering adds no retention period
  of its own, so this window is put up for a decision rather than applied. Attaching refuses once the appeal
  is no longer open, so an upload left unattached at the ruling waits out the rest of its window. Attach
  and the purge job both lock the upload row, so an upload at the end of its window ends either attached
  and held, or purged, never both.
- **FR-021** (READING D109 item 6): While `retention_hold = evidence` and `purge_after` is in the future
  or null, no user action, account deletion, closure stage or cleanup job removes or hides the file.
  Only the purge job removes it, and only after `purge_after`. An evidence upload not yet attached has
  no hold and is not covered (FR-020a).
- **FR-022** (D82; response headers PROPOSAL): Reading an evidence file requires
  `Scope::EvidenceReview`; `Scope::AppealRule` alone discloses no file, count or thumbnail. Every read
  is audited inside its own transaction with the scope grant, the target and database time, and answers
  `Cache-Control: private, no-store`, a constant content type from the disarmed kind,
  `X-Content-Type-Options: nosniff` and a sandboxing `Content-Security-Policy`.
- **FR-023** (D109 item 8; D78; D82): An evidence file is not verified evidence. Every surface that shows
  one labels it an unverified assertion by its submitter, and no appeal outcome moves money.

### Chat attachments (storage half)

- **FR-024** (RULED D105; D107 item 2 reading): Only signed-in accounts upload attachments. A
  conversation delete hides its attachments at once; they are purged no later than the conversation.
- **FR-025** (PROPOSAL): An attachment not referenced by a sent message within 24 hours is purged.
- **FR-026** (PROPOSAL, aligned with the spec 021 package): PNG, JPEG and WebP
  (disarmed) and UTF-8 text; no PDF; at most 4 per message. Spec 021 owns the surface and the count.
- **FR-027** (D109 constraint 1; D107 item 3): A file reaches a model only on a route whose zero
  retention and no-training posture is verified per model (spec 021's gate). This store gives no model
  access by itself.

### Voice

- **FR-028** (RULED D109 item 2; constraint 2): Voice audio is never written to this store, to Postgres
  or to any other backed-up store. Voice ships as its own feature with its own protocol revision; this
  spec only records that the uploads store is not where audio goes.

### Purge, audit and deadlines

- **FR-029** (D109 constraint 7; spec 012 FR-053): A scheduled worker job purges every upload whose
  `purge_after` has passed, whose `hidden_at` is set with no retention hold, or which no submitted record
  named within 24 hours of its upload (evidence uploads, FR-020a; chat attachments, FR-025). For each
  it deletes the object (storage contract v2 `delete`, idempotent on absence), deletes the `upload_key`
  row for sealed uploads, sets `purged_at`, clears the upload row's `sha256`,
  and writes an append-only `p_uploads.purge_receipt` row: upload id, surface, subject ref, rule
  applied, object-deleted time, key-destroyed time, job run id. **No content and no content digest**
  survive the purge anywhere, because a digest of a file can confirm possession of that file. For the
  same reason an evidence record in another feature stores the upload id, kind and byte length only,
  never the digest.
- **FR-030** (D107 constraint 2, PROPOSAL values): The job runs at least every 15 minutes. An
  `uploads_purge_overdue` metric counts uploads past their due time by more than 60 minutes, and an
  alert fires on any non-zero value. The live copy must be gone before the operator's next backup, or
  every later backup copies it again; D107 constraint 2 counts the backup rotation as part of the promise.
- **FR-031**: This spec contains **no rewrite of existing avatar objects and no orphan sweep** of
  objects without a row. Either rewrites or deletes user data. If ever proposed, it needs: explicit
  approval; a verified backup of the affected bucket; a recorded dry-run diff of exactly what would change; a grace period
  longer than the longest in-flight upload; and a restore-aware guard that refuses to act on objects
  newer than the last Postgres restore point.
- **FR-032** (PROPOSAL): Storage contract v2 adds `delete(key)` (absence is success) and an opaque
  sealed-object policy that admits only the uploads envelope (a fixed magic header, a version byte, a
  nonce and ciphertext) under a byte cap, so the contract's "a store cannot be handed unchecked bytes"
  rule holds for sealed objects too.

### Abuse limits and request hygiene

- **FR-033** (PROPOSAL): Per-account quotas reset at 00:00 UTC: uploads per day and bytes per day per
  surface (§7). Exceeding one refuses with the limit and when it resets.
- **FR-034** (PROPOSAL): Every upload route applies its byte cap as a body limit before the handler, and
  the web proxy's same-origin guard covers every upload route.

### Accounts, closure and self-host

- **FR-035** (READING D109 item 6; D107 item 1 reading; avatar and unattached-upload PROPOSAL): Account
  closure hides and purges the account's chat attachments and its unattached uploads on both sealed
  surfaces (FR-020a, FR-025). As proposed, it stops serving the avatar at once and purges the live
  avatar object where the avatar has an uploads row, and reports only what it deleted. It **keeps evidence files under their retention
  hold until `purge_after`**, reporting them in closure as retained, not deleted.
- **FR-036** (AGENTS.md §3 self-host): With no KEK, no storage provider and no scanner the stack boots;
  sealed surfaces refuse with a typed reason; nothing about uploads is required.
- **FR-037** (AGENTS.md §2): The uploads plugin disabled or compiled out ships zero bytes to the browser:
  no upload control, script or route on any page.
- **FR-038** (AGENTS.md §3 D64): Upload state a user can see (accepted, refused, hidden, purged) patches
  live on the signed-in page that shows it, and degrades to an honest "as of" when the stream is down.
  Public pages carry no upload bytes, so the 98 performance gate on public page classes is unaffected.

### Legal copy

- **FR-039** (D112 constraint 5; D109 constraint 6): No served page describes an evidence upload, a chat
  attachment or the evidence purge before the product performs it. The Markdown legal drafts follow
  D109; this spec edits no legal file.
- **FR-040** (D109 constraint 6; D85 (b).1): If storage or scanning is ever run by a third party, it is
  a sub-processor and is named before it receives a file. This spec chooses none. Choosing none is not a
  ban: the spec 011 `x-ever-now-d87-appeal-evidence` contract records `upload-subprocessor` as
  `blocked_pending` GATE-027-02, an approved exception to the licence rule and a named sub-processor
  entry, not as prohibited.

## 7. Types, sizes and counts (PROPOSAL)

| Surface | Kinds admitted | Admission | Max bytes each | Count | Daily quota per account | Sealed | Served |
|---|---|---|---|---|---|---|---|
| Seller appeal evidence | PNG, JPEG, WebP | `image_re_encoded` | 5 MB (5,242,880) | 10 per appeal | 30 files, 60 MB | yes | staff only, `EvidenceReview` |
| Buyer evidence | — | — | — | — | — | — | **BLOCKED** |
| Chat attachment | PNG, JPEG, WebP; UTF-8 text | `image_re_encoded`, `utf8_validated` | 5 MB image, 256 KB text | 4 per message (spec 021) | 50 files, 100 MB | yes | the uploader, inside their chat |
| Avatar | PNG, JPEG, WebP | `image_re_encoded` | 512 KB (existing setting) | 1 per handle | 20 replacements | no | public, `GET /v1/avatars/{handle}` |
| PDF and every other kind | — | refused (FR-008) | — | — | — | — | — |

Pixel bounds (PROPOSAL): at most 8,192 px on either side and 40 megapixels decoded, checked from the
header before full decode. The avatar's 512 KB cap is a setting in code, not a ruling (D109 item 7).

## 8. The sealed store and what crypto-shred buys (PROPOSAL)

- **Where the bytes go.** The configured bucket, under the `u/` prefix.
- **Why a key per file.** An operator's bucket backup may keep objects that were deleted from the live
  bucket. Deleting the file's wrapped data key from Postgres does
  remove the ability to read every copy, once no Postgres backup still holds that key row.
- **The bound.** A purged file is unrecoverable once every database backup that holds its key row has
  aged out, so the longest database backup retention is the bound.
- **What it does not protect against.** A KEK compromise together with a database backup that still holds
  a key row exposes that file. KEK loss makes every sealed file unreadable, evidence included.
- **Where the KEK lives.** A secret delivered to the API and worker by the operator. It is never in Git,
  never in a log and never in the database.

## 9. What an operator sets up

- A backup of the bucket and of the database, each with a known retention. The database retention sets how
  long a purged sealed file stays recoverable (§8).
- An escrow copy of `EVER_NOW_UPLOADS_KEK`, kept apart from both backups: without the KEK no sealed file
  can be read.
- An avatar is a public picture and is stored unsealed. Its copies in a backup age out only if the backup
  removes deleted objects.

How a deployment's backups treat uploaded files is GATE-027-07.

## 10. Success criteria

- **SC-001**: A red-green test proves a file past `purge_after` is gone from the store and its key row is
  gone, while a control file on the same appeal inside its period is still readable (D109 constraint 7).
- **SC-002**: A test decrypts a sealed object with its key row present, then proves the same ciphertext
  cannot be opened after the key row is destroyed, using a copy of the object taken before the purge.
- **SC-003**: Account closure with an in-period evidence file leaves the file and its key readable by an
  `EvidenceReview` session; the chat attachments (and, if the proposal is approved, the live avatar
  object with an uploads row) of the same account are hidden at once and purged. A control without the
  retention hold is purged. An avatar object stored with no uploads row is still present after the same
  run (no sweep), and closure does not report it as deleted.
- **SC-004**: Every surface refuses PDF, SVG, HTML labelled as an image, a polyglot image with trailing
  data, an animated image, an over-dimension image and an over-size body, each with a stated reason and
  zero stored bytes; a valid image of each admitted kind is accepted (control).
- **SC-005**: A disarmed image contains none of an injected EXIF tag, an injected text chunk or trailing
  bytes planted in the upload; the control upload without them round-trips.
- **SC-006**: A client-supplied storage locator, URL, base64 body or encrypted payload in any upload or
  evidence request fails validation before any write (the spec 015 `appeal-evidence-invalid-upload.json`
  fixture and its verifier).
- **SC-007**: `Scope::AppealRule` alone reads an appeal with files and learns nothing about them;
  `Scope::EvidenceReview` reads them, and each read writes one audit row.
- **SC-008**: The API and worker refuse to boot with a KEK of 31 or 33 bytes or invalid base64, and boot
  with 32 bytes, logging the fingerprint and never the key (a log scan for the key bytes is part of the
  test, with a planted-key control that the scan can see).
- **SC-009**: `docker compose --profile app up` with no KEK, no storage and no scanner boots, and the
  sealed upload routes answer the typed "not configured" refusal.
- **SC-010**: With the uploads plugin disabled, a signed-in dashboard page ships no upload control or
  script and the upload routes answer 404, with an enabled control.
- **SC-011**: The purge-overdue alert fires on an upload held past its due time in a test database, and
  stays silent with the job running (control).
- **SC-012**: A grep of `specs/` for D87's upload ban finds no line that states it without D109's four
  surfaces beside it.
- **SC-013**: An appeal-evidence upload that no submitted record names is purged by the job once its
  24-hour window has passed, with rule `unattached_expired` and no retention hold ever set; in the same
  run, a control upload on the same appeal that was attached inside its window carries
  `retention_hold = evidence` and is still readable, and an unattached upload still inside its window is
  untouched. The schema refuses an evidence row that holds without being attached, and an attached
  evidence row without the hold (a valid row of each shape is the control).

## 11. Open questions and dependencies

| Id | What it blocks | Source | Status |
|---|---|---|---|
| GATE-027-01 — approve this spec | Every task that adds a migration, route, secret or UI | AGENTS.md §4.1 | **OPEN** |
| GATE-027-02 — the virus scanner | Any kind that is not disarmed; whether disarm counts as scanning | D109 constraint 3 | **OPEN** |
| GATE-027-03 — what "resolution" means, and undecided appeals | The evidence-file route (FR-020) | D109 "does NOT decide" | **OPEN** |
| GATE-027-04 — where buyer evidence goes in | Every buyer evidence surface | D109 item 4 and "does NOT decide" | **OPEN** |
| GATE-027-05 — profile picture screening | Any change to when an avatar publishes | D85 (b).1 | **OPEN** |
| GATE-027-06 — profile media beyond the avatar | Any new profile image surface | D109 item 5 | **OPEN** |
| GATE-027-07 — how backups treat uploaded files | Sealing avatars, KEK escrow, purge promises about backup copies | §9 | **OPEN** |
| GATE-027-08 — chat attachment and profile media retention | Any purge promise beyond FR-024 | D109, D107 "does NOT decide" | **OPEN** |
| GATE-027-09 — uploads on the seller–buyer relay | Any relay upload | D109 "does NOT decide" | **OPEN** |
| COUNSEL — holding evidence files | Real money (D18, D101); the served privacy page | D109 item 8; D81; D112 | Legal review |
| DEP — a seller appeal filing surface | US1 end to end | D76 not in force (§3) | Dependency |
| DEP — spec 021 gates (OG021-03 history; model routing) | Chat attachments past the session; any model reading a file | D107; D104; D109 constraint 1 | Dependency |
| DEP — the KEK secret | Sealed surfaces in a deployment | FR-015 | Set by the operator |

## 12. Out of scope

- Voice capture, transcription and its protocol (a separate feature, spec 021 FR087).
- Text-to-speech (OG021-06).
- Choosing a scanner, a speech-to-text model or any sub-processor.
- Rewriting existing avatar objects, or sweeping objects with no row (FR-031).
- Editing the served legal pages (D112).
- A buyer evidence step or a no-show claim flow (GATE-027-04).
- Moderation of images.

## 13. Where the other specs apply D109

Each of these places states D109's rule beside the D87 rule it narrows:

- Spec 015 — confirmed facts, proposed implementation, OWN015-006, COUNSEL015-002, FR077, FR078,
  FR080, SC021 and the out-of-scope list; `data-model.md`, `plan.md`, `quickstart.md`,
  `research.md`; `contracts/appeal-evidence.schema.json`,
  its fixtures and a verifier (`contracts/verify-appeal-evidence.mjs`); `contracts/openapi-overlay.yaml`.
- Spec 017 — FR-056, US6 and FR-045/FR-047 closure participants, gate 10, §8.
- Spec 018 — FR-061, SC-025, `contracts/README.md`, CHK087.
- Spec 019 — FR-027, FR-030, gate 4.
- Spec 007 — FR-059, SC-019.
- Spec 011 — the `x-ever-now-d87-appeal-evidence` contract block and FR-056's D87 sentence.
- Spec 020 — FR-075, FR-107, SC-023.
- Specs 008, 012, 022 and 024 — beside each D87 upload citation.
- Spec 021 — FR086, FR087, SC016, OG021-05 and its evidence schema; spec 023 `spec.md` and
  `research.md`; spec 011 `plan.md`.
