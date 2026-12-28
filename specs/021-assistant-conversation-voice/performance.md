# Performance and Scale Gates

## Corpus

Evidence uses at least 100,000 marketplace records and 100,000 messages in one account, with a hottest board/profile and realistic message-size/citation/tool distributions. Three-row fixtures may test correctness but cannot support scale claims.

## Browser budgets

| Measure | Gate |
|---|---|
| assistant executed JS before intent | 0 bytes |
| provider/conversation network before intent | 0 requests |
| shell CLS | 0.00 |
| LCP element | board/acquisition content, never assistant |
| Lighthouse mobile performance | target 1.00; any regression investigated with exact element/timing |
| accessibility | WCAG 2.2 AA CI gate |
| shell critical CSS | measured and regression-bounded against approved baseline |
| lazy runtime / voice absence | runtime reported independently; dependency graph proves no voice/audio chunk in Feature 021 (Feature 028 budgets its own) |

Prefetch behavior also needs a field/browser probe because code deferred beyond the Lighthouse window can still cost real users.

## Database gates

- History uses `(scope_kind,scope_id,updated_at,id)` and message `(conversation_id,sequence)` indexes.
- Query-plan evidence rejects sequential scans/unbounded sorts on 100k history.
- Stable cursor traversal has no duplicate/gap under concurrent message/updated-at writes.
- Scope predicate is present before id lookup.
- Currency-specific integer-micros reservation races and kill/restart at `reserved`, `send_started`, provider-accepted, streaming, terminal-observed and usage-reconcile boundaries never exceed a bucket or close/release twice.

## Realtime gates

- Resume from durable sequence after disconnect with duplicate/reordered frames.
- Delta coalescing stays bounded without coalescing terminal/durable states.
- Slow consumers cannot create unbounded per-connection memory.
- Cancellation-to-visible-stop and provider reconciliation latency are recorded separately.

## Provider gates

Record TTFT, terminal latency, requested/served provider+model and the serving host (D104), fallback, cancellation, provider attempt id, dispatch phase and integer actual cost micros/currency/scale. Absolute thresholds are configuration (OG021-01/02). If OG021-01 is approved, a protected real OpenRouter lane must make a real request and fail on skip/pending; if blocked, a protected disabled lane must prove zero dispatch. Provider outage transitions to deterministic fallback.

## Evidence integrity

All measurements bind the evidence document's single exact SHA, package fingerprint, dependency/decision/schema digests, corpus seed/counts, browser/runtime version, command and artifact URL. Browser evidence contains real Chromium, Firefox and WebKit artifacts for account grounding, signed-out absence, account preview, isolation, lifecycle and voice absence. A skipped/pending/timeout lane fails; lanes cannot substitute a different SHA.
