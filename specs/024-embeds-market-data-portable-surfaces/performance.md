# Feature 024 Performance and Capacity Gates

OG024-08 owns numeric thresholds. Every report records before/after values and the approved budget/config digest.

## Corpora

| Corpus | Minimum | Purpose |
|---|---:|---|
| host page | 1, 10 and 100 components | loader/DOM/style/connection/host web-vital cost |
| realtime | 100,000 public topics with bursts/gaps/reorder/tombstones | fanout/multiplex/reconcile/breaker |
| assets | 100,000 profile/tag/day/stats/moment/QR/shields variants | deterministic render/cache/purge/fallback |
| Index | 100,000 and 1,000,000 sale/correction facts | aggregation plans/rebuild/privacy/correction |
| routes | complete generated inventory | framing/cache/CORS/security-header proof |

Synthetic data is marked and rejected by production inputs.

## Host before/after gate

On representative neutral third-party pages, capture LCP/INP/CLS, bytes, requests, main-thread time, memory and connections before embeds and after 1/10/100 components at desktop/mobile, warm/cold cache, JS disabled, slow network and reduced-data. Ever Now page Lighthouse is not host evidence. CLS must be exactly zero under live patches.

## Realtime gate

Measure one-runtime connection count, topic subscribe churn, queue/fanout lag, coalescing, reconnect amplification, snapshot reconciliation, memory/CPU and breaker recovery at 100k topics. Inject event gaps/duplicates/reorder/stale versions/soft close/suspend/tombstone and browser background throttling.

## Asset gate

Measure deterministic byte digest, render CPU/memory/time, cache hit/miss/purge, fallback rate and correction-to-every-variant freshness over 100k assets. Adversarial text/image/font/layout inputs stay bounded. CDN evidence binds content hash/template/source versions.

## Index gate

Capture indexed aggregation plans, rows/buffers/WAL/temp use, build/catch-up/publish/correction time and deterministic digest at 100k/1m realistic currency/kind/locale/category skew. Privacy suppression and correction do not create unbounded per-cell or row-level publication.

## Evidence integrity

Lane records exact SHA, package/dependency/runtime/template/methodology/config/decision digests, browser/CDN/DB versions, corpus count/digest, command, timing, exit and artifacts. Missing host-before baseline, undersized corpus, stale asset, skipped real-browser framing or simulated browser/CDN proof fails.

The canonical expected-lane manifest always names eleven lanes. A partial CI lane records
`scope=partial` and cannot change that count. Full verification requires `scope=full`, all eleven
artifact paths/digests, one exact Git SHA and non-simulated `passed` artifacts; D89 currently proves
only its independent static/absence lane.
