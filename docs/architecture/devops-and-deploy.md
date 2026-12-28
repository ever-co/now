# DevOps and deployment

## Self-host (constitution VIII)

`docker compose up` = the app plus Postgres, nothing else required; every other service is
additive via profiles; configuration is env vars with safe defaults. If a change makes the
one-command path harder, it is the wrong change.

The images: `ever-now-web` (Node/SSR) + `ever-now-api` (Rust/axum, migrations on boot
under the advisory lock) + `postgres:17-alpine`, `ever-now-admin` behind an optional profile. The
self-host path runs the **same images a hosted deployment runs**; there is no separate all-in-one image.
[`docker-compose.yml`](../../docker-compose.yml) runs Postgres by default (with the healthcheck the
app waits on) and the api, worker and web images under the `app` profile
(`docker compose --profile app up`). The Dockerfiles, the image table and every variable are in
[`deploy/docker/README.md`](../../deploy/docker/README.md).

## The deploy path: images → GitOps → Kubernetes

- **Three environments:**

  | Env | Host | Branch | Image tag |
  |---|---|---|---|
  | dev | `now-dev.ever.co` | `develop` | `:dev` |
  | stage | `now-stage.ever.co` | `stage` | `:stage` |
  | prod | `now.ever.co` | `main` | `:prod` |

  Branches **cascade `develop` → `stage` → `main`; never cherry-pick** (AGENTS.md §6). `main` is
  production. Environment subdomains do not violate D14's one-domain rule — they are
  environments, not product surfaces; admin gets its own origin per environment (D26).

- **Images** build in CI ([`.github/workflows/k8s-build.yml`](../../.github/workflows/k8s-build.yml))
  and push to `ghcr.io/ever-co/ever-now-{api,worker,web,admin}` with the environment tag plus an
  immutable `:sha-<gitsha>`. The first push must come from CI so the GHCR package is linked to the
  repository — an unlinked package refuses the push with 403.

- **Deploy is GitOps**: the Kubernetes manifests live in a separate GitOps repository, a GitOps
  controller syncs them, and an image updater tracks the image tags and writes digests back.

## Topology notes for a Kubernetes deployment

- **Two Ingress objects**: the main one, and a separate `ing-ever-now-rt` for `/rt/*` with proxy
  buffering off, long timeouts and gzip off — the server half of the SSE headers in
  `crates/api/src/sse.rs`. Cloudflare cache rules bypass `/rt/*` and disable compression on it.
- **Spread replicas over nodes**: `maxSurge: 1` rolling updates, PodDisruptionBudgets, and
  `topologySpreadConstraints` in the manifests.
- **HPA + SSE is the sharp edge**: scale-down kills streams and triggers reconnect stampedes
  (conservative scale-down: one pod per five minutes after fifteen calm); CPU is a poor signal for
  a push workload (10k idle streams ≈ no CPU); **graceful drain is application work** — on
  SIGTERM: stop accepting streams, send jittered `retry:` + a reconnect control frame, close over
  a spread interval (`terminationGracePeriodSeconds: 120`, `preStop` sleep). Without it every
  deploy is a synchronised reconnect of the entire audience.
- **Take a backup of Postgres first** before touching anything data-bearing. The D68 refusal semantics (one database or refuse to boot) hold in every environment.
- **Object storage must be S3 the moment there is more than one API replica.** Avatars are stored
  through the `ever-now-storage-api` seam, and the composition root picks the provider by which
  variable is set: `EVER_NOW_STORAGE_S3_BUCKET` → the S3 provider, else `EVER_NOW_STORAGE_DIR` → the
  filesystem provider, else no store and the avatar routes answer `503`. The filesystem provider is
  **per-node**, so with replicas spread over nodes one pod serves a picture and the others answer
  `404`. An in-cluster S3-compatible store reached by a `.svc` service name needs
  **path-style** addressing (a `.svc` service name has no wildcard DNS beneath it, so
  virtual-hosted addressing resolves nothing). The endpoint, bucket, region and
  path-style flag belong in the ConfigMap; the access key id and secret access key are the two
  values that do not — the API carries their variable NAMES and never logs either. Full table:
  [`deploy/docker/README.md`](../../deploy/docker/README.md) § Object storage.

## Where the site thinks it lives — `EVER_NOW_WEB_URL`

**One variable decides every absolute URL the web app publishes**, and it is the one that already
existed. Spec 016 FR-078 rules `EVER_NOW_WEB_URL` the *sole* public-origin input in both Rust and Node;
`crates/api` builds magic-link and OAuth return URLs from it, `crates/worker` builds notification
deep links from it, and `apps/web` builds every `rel=canonical`, every JSON-LD
`url`, both `og:image` pointers, all three sitemaps, `/llms.txt`, `robots.txt`'s `Sitemap:` line,
the seller page's markdown alternate and `/docs/mcp`'s instruction to agents from it too
([`apps/web/site-origin.mjs`](../../apps/web/site-origin.mjs), re-exported to the app as
`~/site-origin`).

| Environment | `EVER_NOW_WEB_URL` |
|---|---|
| dev | `https://now-dev.ever.co` |
| stage | `https://now-stage.ever.co` |
| prod | `https://now.ever.co` |

Each environment sets the value in the ConfigMap the web Deployment takes whole through `envFrom`.
One image, three environments, one variable.

Rules the resolver keeps, all held by `apps/web/src/site-origin.test.ts`:

- **Absolute HTTP(S) origin only** — no credentials, no path, no query, no fragment (FR-078). A
  trailing slash is accepted and normalised away, matching `github_redirect_uri`'s
  `trim_end_matches('/')` on the Rust side.
- **A malformed value refuses to boot.** It throws at module load, and `serve.mjs` imports the SSR
  handler at boot — the same posture `crates/api/src/main.rs` takes, rather than serving a whole
  site of quietly wrong URLs.
- **Unset falls back to `http://127.0.0.1:8991`**, the same default the two Rust binaries use, so an
  unconfigured stack cannot have a mail link and a canonical that disagree.
- **In a browser the origin is `location.origin`** — the document's own address, which is not a
  request-derived origin in FR-078's sense (that rule is about a server believing
  `X-Forwarded-Host`).

Two gates keep it that way: `tools/check-canonical-origin.mjs` fails on a literal public origin
anywhere under `apps/web` that is not a test (in `preflight.sh`, with a self-test that plants all
eight forbidden shapes and a correct control), and `apps/web/e2e/canonical-origin.spec.ts` asserts
that every absolute URL on seven surfaces names the host that served them — its first test being
the control that the predicate rejects a wrong host at all.

## CI gates

Today: one workflow, [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml) — **gates**
(runs [`tools/preflight.sh`](../../tools/preflight.sh) whole: fmt, clippy, tests against real
Postgres, cargo deny, the five guard scripts with self-tests, biome, typecheck, web tests + the
patcher budget) and **performance** (`tools/measure.mjs`: seed the 100k corpus first, assert the
SSR contract, run Lighthouse, upload the report). The full inventory is in
[testing-and-verification.md](testing-and-verification.md).

### The gate that reads the DEPLOYED site

Everything above reads the bytes this repository produces. Two kinds of defect are invisible to
all of it, because the bytes are correct and something between the renderer and the reader is not:

* **An edge that rewrites the page.** Cloudflare's Email Address Obfuscation turns every published
  contact address into `[email protected]` and a `/cdn-cgi/l/email-protection` link that answers
  **404** — which makes the vulnerability-disclosure address on `/security` unreadable without
  JavaScript.
* **A route that answers a credential-free request with `422`**, telling an unauthenticated prober
  the wire shape of an endpoint they may not call.

Neither can be found any other way, so the probing is checked in:
[`tools/audit-live.sh`](../../tools/audit-live.sh). Read-only, one hop from a fixed seed list,
bounded and sequential — safe against production, which is the environment whose answers matter.
It checks that every same-origin link resolves, that every URL the sitemap ADVERTISES answers (the
promise, not just the children), that a published address survives the edge, that a credential-free
request is answered by its credential rather than its body, and that `llms.txt` keeps its promises
to agents.

Every check carries a control, and the first one guards all the others: a Cloudflare 401 and an
application 401 are the same three digits, so the script proves the gate opens before reading any
status as the application's answer. Exit code is the number of findings.

Not wired into `preflight.sh`: it needs a deployed environment and a gate credential, and a gate
that cannot run is one people learn to skip. Run it after a cascade lands.

## Observability

Tracing uses `tracing` with a JSON subscriber (`println!` is lint-denied in libraries), so a
deployment collects structured logs from standard output. See
[`deploy/docker/README.md`](../../deploy/docker/README.md) for the variables.

## The release flow, end to end

1. PR into `develop` — CI gates green, spec approved where required (constitution VI).
2. Merge → `:dev` image → Image Updater rolls dev → verify against `now-dev.ever.co`.
3. Cascade `develop` → `stage` (merge, never cherry-pick) → `:stage` → stage.
4. Cascade `stage` → `main` → `:prod` → prod. Prod deploys only from `main`.
5. Verification loops until the change is observed done — a watcher that only greps for success
   is worse than none.

## Sources

- [`docker-compose.yml`](../../docker-compose.yml); [`tools/preflight.sh`](../../tools/preflight.sh); [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml)
- [`AGENTS.md`](../../AGENTS.md) §6 — cascade rule; [`.specify/memory/constitution.md`](../../.specify/memory/constitution.md) — principle VIII; Development Workflow
- [`deploy/docker/README.md`](../../deploy/docker/README.md) — images, Dockerfiles, variables, the one-command self-host
