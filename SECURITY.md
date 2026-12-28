# Security Policy

Thank you for helping keep Ever® Now™ and its users safe. This page explains how to report a
security vulnerability and what happens after you do.

## Supported versions

Security fixes are made on the `develop` branch and ship with the next deployment. We support:

| Version                                         | Supported                        |
| ----------------------------------------------- | -------------------------------- |
| The `develop` branch                            | Yes                              |
| The hosted service at <https://now.ever.co>     | Yes                              |
| Older commits and images built from them        | No: please upgrade to the latest |

This covers everything in this repository: the API, the worker, the CLI, the web app, the staff
console, the plugins and the Docker images we publish from it (`ghcr.io/ever-co/ever-now-*`).

## Reporting a vulnerability

**Please do not report security vulnerabilities in public GitHub issues, discussions or pull
requests.**

Report them privately, in one of these two ways:

1. **GitHub private vulnerability reporting (preferred):** open
   <https://github.com/ever-co/now/security/advisories/new>. Only you and the maintainers can see
   the report, and we can discuss it, prepare the fix in a private fork and publish the advisory
   from the same place.
2. **Email:** <mailto:security@ever.co>.

Please include as much of the following as you can:

- the affected component (API endpoint, web page, staff console, worker, plugin, Docker image) and
  the commit or image tag;
- the type of issue (for example authentication bypass, missing authorization, capability
  escalation across the plugin boundary, injection, XSS, SSRF, secret exposure);
- step-by-step instructions to reproduce it, with a proof of concept if you have one;
- the impact: what an attacker can do, and what access they need first;
- any configuration the issue depends on (payment rail, demo mode, environment variables, reverse
  proxy).

We treat anything touching the money path (bids, captures, refunds, payouts, the ledger),
authentication and session handling, capability escalation across the plugin boundary, and
anything that could expose a payment credential or a user's personal data as critical by default.

Please test only against your own installation (for example a local `docker compose` stack). Do not
test against <https://now.ever.co> or other people's data, do not attempt real payments or
payouts, and do not run denial-of-service or spam tests against our services.

## What happens next

- We aim to acknowledge your report promptly, and we keep you updated while we investigate and fix
  it.
- We fix confirmed issues on `develop`, deploy the fix, and publish a GitHub Security Advisory
  (with a CVE when one applies) once the fix is available.
- We credit reporters in the advisory, unless you ask us not to.
- Please keep the details private until the advisory is published.

## Security notes for self-hosting

- Every configuration variable, and which ones are secrets, is listed in
  [`deploy/docker/README.md`](deploy/docker/README.md). Secrets belong in your deployment's secret
  store: never in the repository, a test fixture or a log line.
- The in-memory fake payment rail runs only with `EVER_NOW_DEMO_MODE=1`, and a live payment key
  boots only with its explicit acknowledgement; do not run a public deployment in demo mode.
- Set `EVER_NOW_WEB_URL` to the origin your users see, and serve the web app and the API over HTTPS,
  with real-time connections over WSS.
- Run the staff console (`apps/admin`) on its own origin, separate from the public site.
