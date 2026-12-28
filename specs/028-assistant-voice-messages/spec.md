# Feature Specification: Assistant Voice Messages

**Status**: Draft — created from ruling D109 because Feature 021 FR087 requires a D87-amending decision to arrive as a new feature with a new protocol/API revision. Nothing here is approved: this spec awaits approval, voice consent and supported locales are unruled, the speech-to-text model is unconfirmed, the virus scanner is unchosen, and what happens to audio when transcription fails is unruled. No plan or tasks exist yet; they follow approval.
**Input**: D109 item 2 — "Signed-in users record a message; it is transcribed through a zero-retention speech-to-text model and the audio is not kept after transcription."

## Why a separate feature

Feature 021 (`specs/021-assistant-conversation-voice/`) keeps voice out of its v1 text protocol. Its FR087 says that a decision amending D87 "requires a new feature and protocol/API revision", and D109 binding constraint 4 repeats it: voice is "a new feature with a new protocol revision, not a flag inside spec 021". D109 is that decision. Feature 021 keeps its v1 absence gates, so audio may exist only in this feature's declared modules and routes.

## What is ruled

| Source | Ruled | Where it lands here |
|---|---|---|
| D109 item 2 | Signed-in users may send a voice message; it is transcribed through a zero-retention speech-to-text model; the audio is not kept after transcription | FR-001, FR-003, FR-004 |
| D109 item 7 | Every upload surface gets private storage, virus scanning and type/size limits; engineering sets the limits for each surface. Voice messages in chat are one of the four surfaces D109 opens | FR-007–FR-010 |
| D109 item 9 | The D87 audio exception is granted; raw-audio retention and provider deletion are answered by the two terms above | OG021-05 partly answered |
| D109 binding constraint 1 | Zero retention and no training on the transcription route are verified before any audio leaves the platform, per model, re-verified on any model or routing change, OpenRouter's own retention included | FR-004 |
| D109 binding constraint 2 | "Not kept" holds for backups too: raw audio stays out of every backed-up store, or is proven gone before the next backup runs | FR-003 |
| D109 binding constraint 3 | Engineering cannot pick the virus scanner freely: the licence rule bars GPL code such as ClamAV from the product path, and a hosted scanner is a third-party service; if no permissively licensed scanner does the job, the choice is left for a ruling | FR-009 |
| D105 | The assistant is for signed-in accounts only | FR-001 |
| D107 item 3 and "What this does NOT decide" | A transcript the user sends is chat text, kept and deleted with its chat; every model a chat turn reaches is zero-retention | FR-005 |
| D108 (Feature 021 FR054) | A change the assistant prepares needs its server-built preview and the person's own Confirm; chat text never approves one | FR-002 |

D109 item 2 does not say whether a transcript is sent at once or first shown as a draft. That is proposal P-028-01, not a ruling.

## Not ruled — open questions

None of these may be decided in code. The first five are on the open-questions list; the rest are left open by D109 itself and are not yet framed as questions:

- **Voice consent wording** (D109 item 9).
- **Supported locales** (D109 item 9).
- **The speech-to-text model.** D104 did not choose it and D109 does not either. An engineering candidate and its zero-retention check are recorded in the OpenRouter assistant and speech-to-text measurement as to be measured; nothing here names a model as chosen.
- **Whether speech-to-text spend counts against D106's $50-a-day ceiling.**
- **The virus scanner** (D109 binding constraint 3). Whether audio that is held only in memory and never stored may meet D109 item 7's scanning default another way is also the call, as a named exception, not engineering's.
- **What happens to audio when transcription fails** (D109 "What this does NOT decide"). The draft Privacy Policy's "failed transcriptions are not stored at all" fits the ruling but is a draft. FR-003 carries only the ruled part.
- **Whether voice counts as biometric data** — with counsel (Privacy Policy counsel item 11).
- **Text-to-speech** stays behind Feature 021's OG021-06; nothing here implies it.

## User scenario

### US1 — Speak instead of typing (P1)

A signed-in account holds the microphone control in the assistant composer, speaks, and releases. The recording is checked against the voice route's type and size limits and scanned, then sent once for transcription. *Proposed (P-028-01), not ruled:* the transcript appears in the composer as an editable draft, and nothing is sent to the assistant until the person sends it as an ordinary text message. After a successful transcription the audio is gone. What happens to it when transcription fails is not ruled.

**Acceptance**

1. A signed-out visitor sees no microphone control and no voice route answers them (D105).
2. *Proposed (P-028-01), not ruled.* The transcript lands in the composer and is not sent without the person's own send action. Whatever is approved, a transcript never approves a change (FR-002).
3. After a successful transcription, no copy of the audio exists in any database table, object store, log or backed-up volume, and a canary recording proves it. No audio reaches a backed-up store at any point, whatever the outcome (FR-003).
4. A body with a type outside the allowlist, or one that crosses the byte or duration cap, is refused before it is buffered past the cap, and no provider call is made (FR-007, FR-008).
5. No microphone control renders while any of these is true: no zero-retention speech-to-text endpoint answers; consent, locales or the failed-transcription path are not ruled; no scanner is chosen and no exception is granted (FR-006, FR-009).

## Functional requirements

- **FR-001** Voice input MUST be available only to a signed-in account; the voice route refuses a request without a Feature 007 session before reading its body.
- **FR-002** A transcript MUST never count as consent for any change: a change still needs its server-built preview and the person's own Confirm (Feature 021 FR054, D108). *Proposed (P-028-01), not ruled:* the transcript becomes an editable draft in the composer and reaches the assistant only when the person sends it as a Feature 021 `message.send`.
- **FR-003** Raw audio MUST NOT be written to any store a backup copies, or MUST be proven gone before the next backup runs (D109 binding constraint 2). It MUST be discarded when a successful transcription ends (D109 item 2). What happens to audio when transcription fails is not ruled. No retention, retry or discard rule for failed audio is built as a default, so FR-006 keeps the route unmounted until it is decided.
- **FR-004** No audio MAY leave the platform until the transcription model's zero retention and no training are verified per model through a re-runnable check, OpenRouter's own retention included, and re-verified whenever the model or routing changes (D109 binding constraint 1).
- **FR-005** A sent transcript is chat text: it follows Feature 021's retention (D107) and content boundary, and never appears in a log or analytics sink.
- **FR-006** Until voice consent, supported locales and what happens to audio when transcription fails are decided, the microphone control and the voice route MUST NOT mount. Any implementation of the failure path would otherwise decide it in code.
- **FR-007** The voice route MUST accept only an allowlisted audio type (D109 item 7). It checks both the declared content type and the body's own container signature before buffering, and it refuses anything else with no provider call. Engineering sets the list; the proposed list is P-028-06.
- **FR-008** The voice route MUST enforce a byte cap and a duration cap as the body arrives (D109 item 7). A body that crosses either cap is refused before it is buffered past the cap or sent to a provider. Engineering sets both figures; the proposed figures are P-028-05 (duration) and P-028-07 (bytes).
- **FR-009** Audio MUST pass virus scanning before it leaves the platform for transcription (D109 item 7), through the scanner seam Feature 027 defines. The scanner is an open question under D109 binding constraint 3. Only a ruling may grant a named exception for audio that is held in memory and never stored; engineering does not waive the default. Until a scanner is chosen or an exception is granted, the voice route MUST NOT mount.
- **FR-010** Any buffer that holds audio before or during transcription MUST be private (D109 item 7): never publicly addressable, never reachable by another account or session, and never a store a backup copies (FR-003). Proposal P-028-02 (memory only) is one way to meet this.

## Protocol and API revision

This feature revises Feature 021's contract rather than extending it in place:

- **API**: a new same-origin route that accepts one audio body from a signed-in session, within FR-007's type allowlist and FR-008's caps, and returns a transcript. It is the only audio ingress in the product.
- **Protocol**: a revision of `ever_now.assistant.v1` that lets a user message record that it began as a voice transcript. Feature 021's v1 frames stay text-only.

The exact shapes are not written yet; they follow approval of this spec.

## Proposed engineering design (awaiting approval)

None of these is ruled.

| Id | Proposal |
|---|---|
| P-028-01 | The transcript is an editable draft, never auto-sent. |
| P-028-02 | Audio is held in memory only and never stored. |
| P-028-03 | A zero-retention inventory guard refuses to dispatch audio when the routing can reach an endpoint that is not zero-retention. |
| P-028-04 | Speech-to-text calls use a dedicated OpenRouter key, separate from both the assistant's and the moderation screen's (set up by the operator). |
| P-028-05 | A recording is capped at 120 seconds. |
| P-028-06 | The audio allowlist is the containers that the supported browsers' recorders produce (WebM/Opus, Ogg/Opus and MP4/AAC), each checked by its container signature. |
| P-028-07 | The byte cap is the duration cap at the highest bitrate an allowlisted type permits, plus container overhead, fixed in configuration. |

## Approval gates

| Gate | Status |
|---|---|
| Feature 021 OG021-05 (voice) | **Partly answered by D109**: D87 audio exception granted; raw-audio terms set. **Open**: voice consent, supported locales. |
| Speech-to-text model | **Not ruled**; the engineering candidate is to be measured. |
| Speech-to-text spend against D106 | **Not ruled**. |
| Virus scanner (D109 binding constraint 3) | **Not ruled**; the voice route does not mount until a scanner is chosen or a ruling grants a named exception (FR-009). |
| Audio when transcription fails | **Not ruled**; the voice route does not mount until it is (FR-003, FR-006). |
| This spec | **Awaits approval**; no plan, tasks or code until then. |

## Dependencies

| Feature | Needs |
|---|---|
| 007 | the signed-in session the voice route admits |
| 021 | the composer, the v1 `message.send` frame, retention and the content boundary; its v1 absence gates stay in force outside this feature's declared modules |
| 027 | the virus-scanner seam and the type- and size-limit conventions every upload surface shares (D109 item 7), to be published by Feature 027; not the uploads store, because audio is not kept (FR-003) |
