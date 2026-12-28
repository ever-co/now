# Assistant WebSocket Protocol

## Endpoint and authentication

`GET /v1/assistant/ws` upgrades only after same-origin web admission supplies exactly one carrier: Feature 007's deployed `__Host-ever_now_session` (loopback `ever_now_session`) forwarded as one canonical `x-ever-now-session`. A missing session, duplicates/folding, a malformed carrier or an unknown carrier fail before upgrade. *Withdrawn (D105): the alternative Feature 021 current-visit `__Host-ever_now_assistant_guest` envelope and its `x-ever-now-assistant-guest` header.* The protocol is versioned by `Sec-WebSocket-Protocol: ever_now.assistant.v1`.

## Envelope

Every JSON frame validates against `assistant-protocol.schema.json` and contains:

- `protocol_version`: exact `1`;
- `frame_id`: sender-generated opaque id;
- `connection_id`: server-issued after `hello`;
- `conversation_id`: when conversation-scoped;
- `type`: discriminant;
- `sequence`: server durable sequence where applicable;
- `ack_sequence`: client's last durably applied server sequence where applicable;
- `payload`: strict per-type object.

Unknown versions/types/properties are rejected with a typed problem and no partial work.

## Client frames

- `hello`: requested protocol, optional conversation id and last acknowledged sequence.
- `message.send`: client idempotency key plus bounded text, and optionally up to 4 Feature 027 upload ids as `attachment_ids` (the limit is proposal P-021-15; attachments stay absent until `DEP021-027-01` closes). Text is the only inline input.
- `response.cancel`: attempt-group id; idempotent.
- `ping`: liveness only.

There is no launch `preview.confirm`, `audio`, inline `attachment` body, `payment.confirm`, `withdraw.confirm`, raw `tool.execute` or arbitrary `action` frame. Preview confirmation is an exact empty-form same-origin HTTP control activation that delegates to Feature 011 with `invocation_surface=web`; model/transport frames never confirm.

## Server frames

- `hello.accepted`: connection id, authorized conversation metadata and next expected client state.
- `message.accepted`: durable message id/sequence and idempotency disposition.
- `assistant.delta`: ordered non-durable rendering delta within an attempt; never commit evidence.
- `assistant.completed`: durable final assistant message sequence and citation ids.
- `tool.status`: redacted proposal/validation/run/result state and exact registry digest.
- `preview.ready`: non-authoritative projection keyed by exact Feature 011 `action_id`, integer `contract_version`, `manifest_digest`, `side_effect_class=non_money_write` and expiry.
- `problem`: RFC 9457-shaped typed failure with safe correlation id.
- `resume.complete`: highest replayed sequence.
- `pong`.

## Ordering and replay

Durable server frames use monotonically increasing conversation sequences. On reconnect the client supplies the last fully applied sequence; the server scope-checks the conversation then replays `sequence > ack` in ascending order. Duplicate `message.send` frames are resolved by idempotency. Transport delivery never confirms or repeats a domain action.

## Backpressure

The server bounds pending outbound bytes and delta frequency. It may coalesce assistant text deltas but may not coalesce durable messages, tool terminal states, preview availability or handoff state. A slow consumer receives a typed close code and can resume from the last durable sequence.

## Cancellation and ambiguity

Cancellation stops further visible deltas and marks intent to cancel the provider call. Provider billing may still arrive and is reconciled. If a tool might have committed before cancellation/timeout, the server looks up its canonical receipt; it never regenerates or blindly retries the tool.

## Privacy

Visible frames contain redacted args/results and public citation metadata. Provider prompts, secrets, cookies, capability evidence, private evidence URLs and cross-account identifiers are forbidden. Close/problem text is existence-safe across scopes.

## Voice-disabled rule

The v1 production protocol has no audio frame, audio parser, mic bridge or STT dispatch. Binary frames, audio-shaped JSON and inline file bytes are rejected before payload processing. *Amended (D109): D87 no longer blocks voice; voice arrives as Feature 028's protocol revision, never as a v1 frame.*

## Money dependency

No money handoff frame or HTTP resource exists in v1. `DEP021-010-01` remains blocking until Feature 010 publishes a reciprocal assistant port containing its exact `PaymentOperation` truth and Feature 011 publishes the composed `ActionRun` handoff. Feature 021 must not create an intent id, outcome enum, terminal status or receipt proxy while that port is absent.
