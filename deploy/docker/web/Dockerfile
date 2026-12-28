# syntax=docker/dockerfile:1
# =============================================================================
#  Ever Now — the web app (`@ever-now/web`): a SolidStart 2 build served by `apps/web/serve.mjs`.
#
#    docker build -f deploy/docker/web/Dockerfile -t ever-now-web .
#
#  Build from the repository ROOT: the install is a pnpm-workspace install and the lockfile is
#  the workspace's. At runtime the container needs EVER_NOW_API_URL — serve.mjs proxies /v1, /rt,
#  /out, /og, /badge and /mcp there — because a web container that cannot reach the API is a site
#  whose boards never move and whose bids never land. (The proxied list is
#  apps/web/api-proxy-paths.mjs; /mcp was missing from it, so the MCP server answered 404 with an
#  HTML page at every public origin while serving five tools behind this container.)
# =============================================================================

FROM node:26.12.1-alpine AS base
# pnpm is pinned by `packageManager` in the root package.json; corepack reads that pin, and
# naming it again here means an image cannot quietly build with a different pnpm than the one
# that wrote the lockfile.
# Node 25+ no longer ships corepack (on node:26 a bare `corepack enable` exits 127), so install it
# from npm first.
RUN npm install -g corepack@0.36.0 && corepack enable && corepack prepare pnpm@10.34.5 --activate
WORKDIR /repo

# ── builder ──────────────────────────────────────────────────────────────────
FROM base AS builder
# The internal Verdaccio cache, for in-cluster builds. Empty — a fork, a laptop, a build without
# the var — means the public registry. The lockfile carries integrity hashes and no registry
# URLs, so pointing pnpm elsewhere changes where the bytes come from and nothing about what they
# are.
ARG VERDACCIO_REGISTRY=""
RUN if [ -n "$VERDACCIO_REGISTRY" ]; then echo "registry=${VERDACCIO_REGISTRY}" >> /repo/.npmrc; fi
# Every workspace package.json has to be present for a frozen install to accept the lockfile,
# which is why `packages` rides along even though the web app depends on none of them today.
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml tsconfig.base.json ./
COPY apps apps
COPY packages packages
# Filtered to the web app and whatever it depends on, so the root's own tooling (lighthouse,
# turbo, biome) is not downloaded to build a site. `--frozen-lockfile` is the same rule as CI: an
# install that would rewrite the lockfile is a build that must fail rather than drift.
RUN pnpm install --frozen-lockfile --filter "@ever-now/web..."
# The same command a laptop runs: the live scripts (esbuild, with their gzipped size budgets
# ENFORCED — an over-budget patcher fails this layer), the market client, then `vite build`.
RUN pnpm --filter @ever-now/web build
# The production dependency tree, pruned to what package.json declares under `dependencies`
# and laid out as a plain node_modules the runtime stage can copy without the workspace around
# it. `--legacy` because pnpm 10 otherwise insists on injected workspace packages, which this app
# does not use: every dependency it has is a published one.
RUN pnpm --filter @ever-now/web deploy --prod --legacy /out
# The notices for everything that deploy just put into the image, plus the bundled fonts and icon
# paths (spec 035 FR-012): generated from the shipped node_modules itself, so it cannot describe
# a different tree than the one the image carries.
COPY tools/gen-third-party-notices.mjs tools/gen-third-party-notices.mjs
RUN node tools/gen-third-party-notices.mjs --title "ever-now-web" --node-modules /out/node_modules \
    --assets web --root /repo --out /out/THIRD-PARTY-NOTICES.txt

# ── runtime ──────────────────────────────────────────────────────────────────
FROM node:26.12.1-alpine AS runtime
# tini, because serve.mjs installs no signal handlers and Node as PID 1 would ignore the SIGTERM
# that `docker stop` and a pod deletion send, sitting there until the SIGKILL ten seconds later.
# Under tini the signal reaches a child with default dispositions, and the process exits.
RUN apk add --no-cache tini
ENV NODE_ENV=production
WORKDIR /app
COPY --from=builder /out/node_modules ./node_modules
COPY --from=builder /repo/apps/web/dist ./dist
COPY --from=builder /repo/apps/web/public ./public
# What the image is licensed under and what it redistributes (spec 035 FR-012, D121).
COPY LICENSE NOTICE ./
COPY --from=builder /out/THIRD-PARTY-NOTICES.txt ./
LABEL org.opencontainers.image.licenses="Apache-2.0" \
      org.opencontainers.image.source="https://github.com/ever-co/now"
# serve.mjs AND every local module it imports. This list is enforced by
# tools/check-image-modules.mjs, because it has now been got wrong TWICE: first css-inline.mjs and
# then profile-markdown.mjs, each shipping an image that passed its build and then CrashLoopBackOff-ed
# at boot on `Cannot find module`. A missing import is invisible to the build and to every test that
# runs outside the container, so the guard is the only thing that catches it before production does.
# Later misses (origin-digest.mjs, api-proxy-paths.mjs) were caught by the guard rather than by a
# boot loop, within a minute of the import being written.
COPY --from=builder /repo/apps/web/serve.mjs /repo/apps/web/api-proxy-paths.mjs /repo/apps/web/board-filter.mjs /repo/apps/web/server-fn-guard.mjs /repo/apps/web/css-inline.mjs /repo/apps/web/profile-markdown.mjs /repo/apps/web/site-origin.mjs /repo/apps/web/handle-pages.mjs /repo/apps/web/origin-digest.mjs /repo/apps/web/head-rules.mjs /repo/apps/web/html-encoding.mjs /repo/apps/web/package.json ./
# The image's unprivileged user. Nothing here writes to disk, so the files stay root-owned and
# the process has no way to change what it serves.
USER node
ENV PORT=3000
EXPOSE 3000
ENTRYPOINT ["/sbin/tini", "--"]
CMD ["node", "serve.mjs"]
