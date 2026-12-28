# syntax=docker/dockerfile:1
# =============================================================================
#  Ever Now — the staff desk (`@ever-now/admin`): a SolidStart 2 build served by
#  `apps/admin/serve.mjs`.
#
#    docker build -f deploy/docker/admin/Dockerfile -t ever-now-admin .
#
#  Build from the repository ROOT: the install is a pnpm-workspace install and the lockfile is
#  the workspace's. At runtime the container needs EVER_NOW_API_URL — serve.mjs proxies /v1 there,
#  and every page on this desk is a read from the staff API, so an admin container that cannot
#  reach the API is a desk with nothing on it.
#
#  Deliberately the same SHAPE as deploy/docker/web/Dockerfile, differing only where the app
#  does: no esbuild pre-build step (there is no live patcher here), and a `/healthz` the probes
#  use instead of `/robots.txt` — the admin serves one, and a probe on a page would be a probe on
#  the SSR handler and the API behind it.
# =============================================================================

FROM node:26.12.1-alpine AS base
# pnpm is pinned by `packageManager` in the root package.json; corepack reads that pin, and naming
# it again here means an image cannot quietly build with a different pnpm than the one that wrote
# the lockfile.
# Node 25+ no longer ships corepack (on node:26 a bare `corepack enable` exits 127), so install it
# from npm first.
RUN npm install -g corepack@0.36.0 && corepack enable && corepack prepare pnpm@10.34.5 --activate
WORKDIR /repo

# ── builder ──────────────────────────────────────────────────────────────────
FROM base AS builder
# The internal Verdaccio cache, for in-cluster builds. Empty — a fork, a laptop, a build without
# the var — means the public registry. The lockfile carries integrity hashes and no registry URLs,
# so pointing pnpm elsewhere changes where the bytes come from and nothing about what they are.
ARG VERDACCIO_REGISTRY=""
RUN if [ -n "$VERDACCIO_REGISTRY" ]; then echo "registry=${VERDACCIO_REGISTRY}" >> /repo/.npmrc; fi
# Every workspace package.json has to be present for a frozen install to accept the lockfile.
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml tsconfig.base.json ./
COPY apps apps
COPY packages packages
# Filtered to the admin app and whatever it depends on, so the root's own tooling (lighthouse,
# turbo, biome) is not downloaded to build a desk. `--frozen-lockfile` is the same rule as CI: an
# install that would rewrite the lockfile is a build that must fail rather than drift.
RUN pnpm install --frozen-lockfile --filter "@ever-now/admin..."
RUN pnpm --filter @ever-now/admin build
# The production dependency tree, pruned to what package.json declares under `dependencies` and
# laid out as a plain node_modules the runtime stage can copy without the workspace around it.
# `--legacy` because pnpm 10 otherwise insists on injected workspace packages, which this app does
# not use: every dependency it has is a published one.
RUN pnpm --filter @ever-now/admin deploy --prod --legacy /out
# The notices for everything that deploy just put into the image (spec 035 FR-012).
COPY tools/gen-third-party-notices.mjs tools/gen-third-party-notices.mjs
RUN node tools/gen-third-party-notices.mjs --title "ever-now-admin" --node-modules /out/node_modules \
    --assets admin --root /repo --out /out/THIRD-PARTY-NOTICES.txt

# ── runtime ──────────────────────────────────────────────────────────────────
FROM node:26.12.1-alpine AS runtime
# tini, because serve.mjs installs no signal handlers and Node as PID 1 would ignore the SIGTERM
# that `docker stop` and a pod deletion send, sitting there until the SIGKILL ten seconds later.
RUN apk add --no-cache tini
ENV NODE_ENV=production
WORKDIR /app
COPY --from=builder /out/node_modules ./node_modules
COPY --from=builder /repo/apps/admin/dist ./dist
COPY --from=builder /repo/apps/admin/public ./public
# What the image is licensed under and what it redistributes (spec 035 FR-012, D121).
COPY LICENSE NOTICE ./
COPY --from=builder /out/THIRD-PARTY-NOTICES.txt ./
LABEL org.opencontainers.image.licenses="Apache-2.0" \
      org.opencontainers.image.source="https://github.com/ever-co/now"
# serve.mjs AND every local module it imports. `origin-guard.mjs` is one such import (the
# same-origin state-change check — see its module doc): serve.mjs imports it at line 32, so an
# image that copied only serve.mjs would CrashLoopBackOff at boot on `Cannot find module
# /app/origin-guard.mjs` — the exact class of failure the web image hit with css-inline.mjs. The
# k8s-build boot smoke runs this image and would catch a repeat. (dist/, public/, node_modules
# are already above.)
COPY --from=builder /repo/apps/admin/serve.mjs /repo/apps/admin/origin-guard.mjs /repo/apps/admin/package.json ./
# The image's unprivileged user. Nothing here writes to disk, so the files stay root-owned and the
# process has no way to change what it serves.
USER node
ENV PORT=3000
EXPOSE 3000
ENTRYPOINT ["/sbin/tini", "--"]
CMD ["node", "serve.mjs"]
