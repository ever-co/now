# Feature 024 Security and Privacy Model

## Trust boundaries

- Third-party host DOM, embed attributes, postMessage, navigation/callback query and public clients are untrusted hints.
- Canonical profile/auction/payment/settlement/share-moment/moderation sources are trusted only through versioned feature contracts.
- Browser/CDN/renderer/fanout are delivery systems; success there is not business truth.
- Seller-authored text/URLs and Index publication inputs are untrusted data requiring allowlisting/escaping/eligibility.

## Threat/control matrix

| Threat | Control | Known-bad proof |
|---|---|---|
| loader unavailable/blocked | semantic no-JS anchor/server payload | CSP/blocker/network failure remains usable |
| host DOM compromise/overreach | contained custom elements; inspect only own nodes; no global mutation/storage/fingerprint | hostile host cannot extract credential/private state |
| script substitution | immutable versioned URL, TLS, optional SRI+CORS, digest evidence | altered bytes fail integrity/version gate |
| forged payment completion | postMessage/browser return hints only; server confirmation bound to F010/F011/F012/F020 | forged event/query/popup close creates zero truth |
| clickjacking/iframe checkout | central response-header route inventory; only card exception | every non-card route refuses framing in real browser |
| iframe navigation/permission abuse | strict ancestor/sandbox/referrer/permissions and user-activated canonical navigation | iframe cannot top-navigate/capture sensitive APIs silently |
| bidder/buyer leak | redacted F004 events; allowlisted schemas; buyer anonymous default | nested/aliased identity fields rejected/log scan clean |
| SSE topic/enumeration leak | public opaque topics, no credentials, least-data snapshots, rate/connection caps | arbitrary/private topic produces no oracle |
| stale/live rollback | version/cursor monotonicity + snapshot reconciliation | stale/gap/reordered event cannot regress state |
| XSS/style collision | safe text/protocol renderer + contained styles; no seller HTML | malicious profile text/URL is inert |
| asset SSRF/resource bomb | no arbitrary external fetch; allowlisted bounded fonts/images/text/layout | private URL/oversize/decompression/flood controls fail safely |
| asset/Index false claim | canonical settled/rank/rate receipts and correction tombstones | provider/redirect/notification/pending fact cannot publish |
| Index reidentification | aggregate-only cells, minimum count, disjoint dimensions, no row IDs | low-count/cross-cell differencing fixtures suppress |
| hidden FX/method drift | immutable disclosed methodology/currency/FX source/time/digest | mismatched edition/config cannot publish |
| metered feature drift | precise static/schema/API/MCP/SDK/runtime inventory/mutations | forbidden route/state turns red without accounting false positive |

## Privacy

No cookies/local storage/fingerprinting or third-party analytics. Aggregate own-DB counters are approval-gated and contain no stable visitor identifier. URLs/cache/log/asset metadata exclude buyer identity/contact/token/session/evidence URL by default. Public Index contains aggregate cells only. F012 retention/export/delete rules govern any rare ruled opt-in naming receipt.

## Browser policy

Loader and components use public credentialless requests. All sensitive navigation moves top-level to canonical Ever Now. postMessage is exact-origin/source/schema/version checked and hint-only. `frame-ancestors` is a response header, centrally generated and browser-tested; `default-src`/meta tags do not substitute.

## Security evidence

No-JS/CSP/SRI/CORS, hostile host, postMessage/open-redirect, frame inventory/clickjacking, XSS/URL, public-event privacy, stream enumeration/gaps, asset SSRF/resource, Index eligibility/reidentification/methodology and D89 negative controls, all exact-SHA/config bound.
