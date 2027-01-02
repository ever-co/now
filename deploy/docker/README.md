# Containers

Three images, two Dockerfiles, one build context (the repository root). Names are fixed:
deployments are wired to them.

| Image                          | Dockerfile                    | Entrypoint      | Base                  | Port |
| ------------------------------ | ----------------------------- | --------------- | --------------------- | ---- |
| `ghcr.io/ever-co/ever-now-api`    | `rust/Dockerfile` target `api`    | `ever-now-api`    | `debian:bookworm-slim` | 8080 |
| `ghcr.io/ever-co/ever-now-worker` | `rust/Dockerfile` target `worker` | `ever-now-worker` | `debian:bookworm-slim` | —    |
| `ghcr.io/ever-co/ever-now-web`    | `web/Dockerfile`                  | `node serve.mjs` | `node:24-alpine`       | 3000 |

`ever-now-admin` (migrate, seed, healthcheck, verify-ledger, moderation-smoke) ships in both Rust images:
`docker run --rm --entrypoint ever-now-admin -e DATABASE_URL=… ever-now-api:local verify-ledger`.
Both images also carry its earlier name, `ever-now-cli`, as a link to the same binary. The command is not
the `ever-now-admin` *image*, which is the staff web console.

Both Rust images come out of ONE builder stage — cargo-chef caches the dependency graph, one
`cargo build --release --locked` produces all three binaries — so the second target is a cache
hit. Every process runs as a non-root user (`ever_now`, uid 10001; `node` in the web image).

## Build

From the repository root:

```sh
docker build -f deploy/docker/rust/Dockerfile --target api    -t ever-now-api:local    .
docker build -f deploy/docker/rust/Dockerfile --target worker -t ever-now-worker:local .
docker build -f deploy/docker/web/Dockerfile                  -t ever-now-web:local    .
```

The web build takes one optional build-arg, `VERDACCIO_REGISTRY` — an npm registry cache for
self-hosted runners. Empty (the default) means the public registry.

CI does exactly this: `.github/workflows/k8s-build.yml` builds all three on every push to
`develop` / `stage` / `main` and pushes `ghcr.io/ever-co/<image>:<dev|stage|prod>` plus an
immutable `:sha-<gitsha>`. Deploying those images is left to the operator (for example a GitOps
repository with an image updater).

## Run

The one-command self-host — Postgres + api + worker + web, built from this tree:

```sh
docker compose --profile app up
```

Or by hand, against a Postgres you already have:

```sh
docker run -d --name ever-now-api -p 8080:8080 \
  -e DATABASE_URL=postgres://ever_now:ever_now@host.docker.internal:55440/ever_now \
  -e EVER_NOW_WEB_URL=http://localhost:3000 \
  ever-now-api:local

docker run -d --name ever-now-worker \
  -e DATABASE_URL=postgres://ever_now:ever_now@host.docker.internal:55440/ever_now \
  -e EVER_NOW_RAIL=fake -e EVER_NOW_DEMO_MODE=1 \
  ever-now-worker:local

docker run -d --name ever-now-web -p 3000:3000 \
  -e EVER_NOW_API_URL=http://ever-now-api:8080 \
  ever-now-web:local
```

The API applies migrations on boot and binds its listener only afterwards, so `GET /healthz`
answering `200` means the schema is in place — start the worker after that. The one exception is
a database that does not answer at boot: the API then listens without one (data routes answer
`503`), and once the database answers it exits with status `75` so that its restart policy boots
it again with the database — see `EVER_NOW_DATABASE_RECOVERY` below. A plain `docker run` needs
`--restart on-failure` for that restart to happen.

## Environment

### api

| Variable               | Default                  | Meaning                                                                                     |
| ---------------------- | ------------------------ | ------------------------------------------------------------------------------------------- |
| `PORT`                 | `8080`                   | Listen port.                                                                                |
| `EVER_NOW_BIND`            | `0.0.0.0`                | Listen address.                                                                             |
| `DATABASE_URL`         | —                        | Postgres. Optional: without it health and version still answer, data routes answer 503.    |
| `DATABASE_MAX_CONNECTIONS` | `16`                 | The most connections this process's pool opens. Fit every pod's pool (plus 2 each for the live relay) inside the database role's connection limit. Idle connections close after a minute. Not a whole number from 1 up refuses to boot. |
| `EVER_NOW_DATABASE_RECOVERY` | `restart`              | `restart`: an API that booted while its database did not answer exits (status `75`) once it does, so it boots again with it. `off`: it stays without a database until restarted. Anything else refuses to boot. |
| `EVER_NOW_WEB_URL`         | `http://127.0.0.1:8991`  | The web origin magic links land on. Set it to what a browser sees.                          |
| `EVER_NOW_RAIL`            | `fake`                   | The payment rail hashed into every ledger entry: `fake`, `stripe` or `ever-pay`. Must match the worker's. `EVER_NOW_PAYMENTS_PROVIDER` is accepted as its alias; both set and different refuses to boot. Unset on the API, it still starts: the checkout answers 503 and no workspace account can be put on sale (a payee cannot be attached without a rail), which it says once at start-up. |
| `EVER_NOW_PLATFORM_ENTITY` | launch default           | The merchant of record, hashed into every ledger entry. Set it only for a different entity. |
| `EVER_NOW_REQUIRE_AUTH`    | `1`                      | The only accepted explicit value; anything else refuses to boot (D77).                      |
| `EVER_NOW_DEV_MAIL`        | unset                    | Never in a container: it forces a loopback-only bind, so the server refuses to start.       |
| `EVER_NOW_SIGN_IN_PROVIDERS` | every configured door  | The sign-in doors, in order: `ever_id`, `email` (the magic link). Unset = Ever ID first when its client is set, then `email`. An unknown name, an empty list or `ever_id` without a client refuses to boot. Without `email`, `POST /v1/auth/login` answers 404; links already sent still work. |
| `EVER_NOW_HANDOFF_RETURN_ORIGINS` | None | Set the exact HTTPS origins a checkout's `return_to` may name (spec 043), for example `https://shop.example,https://app.example`. Omit paths, wildcards and IP addresses. Invalid values prevent startup. Unset or empty disables returns. Before upgrading, explicitly list any origins you still need, including those used by pending checkouts. |
| `RUST_LOG`             | `info,ever_now=debug`        | Tracing filter.                                                                             |

#### Trials (spec 040)

What a trial costs on this deployment and how long each side has. Set these on the **API**; the
worker reads none of them, because each application keeps its own deadlines. Nobody offers a trial until a seller turns it on for their listing, so the defaults change nothing.

| Variable                       | Default | Meaning                                                                                   |
| ------------------------------ | ------- | ----------------------------------------------------------------------------------------- |
| `EVER_NOW_TRIAL_FEE_MINOR`     | `900`   | The flat fee, in minor units. Below the minimum sale the API refuses to start.             |
| `EVER_NOW_TRIAL_FEE_CURRENCY`  | `USD`   | The fee's currency. A listing in another currency cannot offer a trial.                   |
| `EVER_NOW_TRIAL_MAX_MINUTES`   | `240`   | The longest trial a listing may offer.                                                    |
| `EVER_NOW_TRIAL_VALIDITY_DAYS` | `30`    | How long a paid trial can be used, from its start.                                        |
| `EVER_NOW_TRIAL_PAY_BY_HOURS`  | `48`    | How long an approved applicant has to pay. Then the application expires and the start is free again. |
| `EVER_NOW_TRIAL_DECIDE_BY_DAYS` | `14`   | How long a seller has to decide. Then the application expires.                            |

#### Hours paid out as they are used (spec 039)

| Variable | Default | Meaning |
| --- | --- | --- |
| `EVER_NOW_REFUND_REPORT_WAIT` | `60` | Minutes a buyer's 30-day money-back waits for the seller's last usage reports before the unused hours are counted. 0 to 1440; the API refuses to start on any other value. |

#### Sign in with Ever ID (spec 044)

An OIDC client registered at Ever ID (ZITADEL): a confidential web client, authorization code + PKCE S256,
`client_secret_basic`, scopes `openid email profile`, redirect URI `{EVER_NOW_WEB_URL}/login/ever-id/callback`,
post-logout URI `{EVER_NOW_WEB_URL}/`. Set all three of the client's variables on the **API** (the worker and the
web need none); set none to leave the door out.

| Variable                         | Default                | Meaning                                                                                       |
| -------------------------------- | ---------------------- | --------------------------------------------------------------------------------------------- |
| `EVER_NOW_EVER_ID_ISSUER`        | `https://auth.ever.co` | The issuer. Dev and stage use `https://auth-stage.ever.co`. `https` only (plain `http` on loopback). |
| `EVER_NOW_EVER_ID_CLIENT_ID`     | —                      | The client id. Not secret.                                                                    |
| `EVER_NOW_EVER_ID_CLIENT_SECRET` | —                      | **Secret.** From the secret store, never a ConfigMap. Never logged.                           |

#### Payment rail: Ever Pay (`EVER_NOW_RAIL=ever-pay`)

Ever Pay is the payment processing provider (Ever Pay spec 008): the seller connects their own
Stripe account through Ever Pay, the buyer saves a card once, and a sold slot becomes an Ever Pay
flow on the seller's account — authorized when the slot starts, captured for exactly what accrued
when it ends, with Ever Now's fees as application fees. Compiled in by default (cargo feature
`ever-pay`, beside `stripe`); selecting it is this variable and nothing else. The **API and the
worker** both need the same values.

| Variable                  | Default | Meaning                                                                                              |
| ------------------------- | ------- | ---------------------------------------------------------------------------------------------------- |
| `EVER_PAY_API_BASE`       | `EVER_PAY_URL` | Required (or `EVER_PAY_URL`). Where this server calls Ever Pay — in a cluster usually its service address, e.g. `http://ever-pay-server.<namespace>.svc:8790`. |
| `EVER_PAY_URL`            | the API base | Ever Pay's public origin (e.g. `https://pay-app-dev.ever.co`) — the only Ever Pay address a browser is ever told. |
| `EVER_PAY_SECRET_KEY`     | —       | Required. An `sk_…` or restricted `rk_…` key (`_test_` / `_live_`). A `pk_…` key refuses to boot. Never logged. |
| `EVER_PAY_WEBHOOK_SECRET` | unset   | The secret Ever Pay showed once for the endpoint `POST /v1/webhooks/ever-pay` on the **API** (the web proxy would drop `Ever-Pay-Signature`). In the cluster that is `http://ever-now-api.<namespace>.svc:8080/v1/webhooks/ever-pay` — Ever Pay delivers to an in-cluster host only when its `EVER_PAY_WEBHOOK_ALLOW_HOSTS` names it exactly — created with `include_snapshot: true`. Without the secret deliveries answer `503`. |
| `EVER_PAY_LIVE_MODE_ACK`  | unset   | A live key boots only with the literal `D81-counsel-signed` (the Stripe rail's gate, D81).           |

The rail keeps its own schema (`p_payments_ever_pay`, applied at boot with the others) and needs a
database. Ever Pay must be configured with a zero Ever Pay fee for this account (Q-05).

#### Object storage (seller avatars)

Pictures need somewhere to live. Which provider is live is decided by **which variable is set**, in
this order — and a provider that is configured but cannot be BUILT is a boot failure, never a
silent fall-through to the next one:

| Variable                            | Default     | Meaning                                                                                                 |
| ----------------------------------- | ----------- | ------------------------------------------------------------------------------------------------------- |
| `EVER_NOW_STORAGE_S3_BUCKET`            | unset       | **Selects the S3 provider.** The bucket avatars live in.                                                |
| `EVER_NOW_STORAGE_S3_ENDPOINT`          | —           | Required with a bucket. Scheme, host and port only, e.g. `http://minio.<namespace>.svc:9000`.           |
| `EVER_NOW_STORAGE_S3_REGION`            | `us-east-1` | The region in the SigV4 credential scope. MinIO's default is `us-east-1`.                               |
| `EVER_NOW_STORAGE_S3_ACCESS_KEY_ID`     | —           | Required with a bucket.                                                                                 |
| `EVER_NOW_STORAGE_S3_SECRET_ACCESS_KEY` | —           | Required with a bucket. Never logged: the config carries the variable's NAME, never its value.          |
| `EVER_NOW_STORAGE_S3_PATH_STYLE`        | `true`      | `/bucket/key` addressing. Leave it alone for MinIO — a service name has no wildcard DNS beneath it.    |
| `EVER_NOW_STORAGE_DIR`                  | unset       | Selects the filesystem provider — the self-host default. Used only when no bucket is set.               |

With **neither** set, the API still serves: `PUT /v1/my/avatar` and `GET /v1/avatars/{handle}`
answer `503` rather than accepting an upload they would drop.

`EVER_NOW_STORAGE_DIR` is per-node, so a deployment running **more than one API replica** must use S3 —
otherwise a picture uploaded to one pod is a `404` from the other two. That is why the bucket is
checked first.

A Kubernetes deployment can point at an in-cluster S3-compatible store (path-style); the bucket
and its credentials are provisioned alongside the ConfigMap, and the two secret values are the only
ones that do not belong in Git.

### worker

| Variable               | Default                 | Meaning                                                                                  |
| ---------------------- | ----------------------- | ---------------------------------------------------------------------------------------- |
| `DATABASE_URL`         | —                       | Required: a worker with no queue is a process with no job.                              |
| `DATABASE_MAX_CONNECTIONS` | `8`                 | The most connections this process's pool opens (see the API's row). Not a whole number from 1 up refuses to boot. |
| `EVER_NOW_RAIL`            | —                       | `fake` needs `EVER_NOW_DEMO_MODE=1`; `stripe` and `ever-pay` (alias variable `EVER_NOW_PAYMENTS_PROVIDER`) need their own configuration — for Ever Pay the `EVER_PAY_*` variables above; any provider not compiled into the build refuses to boot. |
| `EVER_NOW_DEMO_MODE`       | unset                   | `1` allows the in-memory fake rail. Run exactly ONE worker on it — its state is in memory. |
| `EVER_NOW_PLATFORM_ENTITY` | launch default          | Same value as the API's, or the chain records two answers to "who was merchant of record". |
| `EVER_NOW_WEB_URL`         | `http://127.0.0.1:8991` | Where notification deep links land.                                                      |
| `RUST_LOG`             | `info,ever_now=debug`       | Tracing filter.                                                                          |

### web

| Variable       | Default                 | Meaning                                                                    |
| -------------- | ----------------------- | -------------------------------------------------------------------------- |
| `PORT`         | `3000`                  | Listen port.                                                               |
| `EVER_NOW_API_URL` | `http://127.0.0.1:8080` | The API, as reachable from the container: `/v1`, `/rt`, `/out`, `/og`, `/badge` are proxied there. |
| `EVER_NOW_BARE_HANDLE_PAGES` | `on` | A seller's page is `/@<handle>` (2026-12-12). `on` (or unset): the bare `/<handle>`, `/<handle>.md` and `Accept: text/markdown` on `/<handle>` still answer, with the `@` address as their canonical. `off`: they answer the site's ordinary 404, with no redirect of any kind; `/@<handle>` and `/t/<handle>` (301 to `/@<handle>`) are unchanged. Any other value refuses to boot. Turn it `off` per environment once every site that links a seller uses the `@` address. |

## Health

- api: `GET /healthz` → `ok` (no database touched, so a slow query cannot become a restart loop);
  `GET /healthz/version` → the crate version.
- worker: no port. It logs `worker running` once the rail and money scope are accepted.
- web: `GET /` → the board HTML.

Both Rust images set `STOPSIGNAL SIGINT`, because the binaries shut down on SIGINT and on nothing
else; the web image runs under `tini` for the same reason. `docker stop` and a pod deletion are
therefore graceful, not a ten-second wait for SIGKILL.
