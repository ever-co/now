#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# The local stack, one command: API + worker + web, torn down together on Ctrl-C.
# Deliberately NOT for tests — the e2e suite boots its own stack on its own ports, and
# `cargo test` must never share a database with a live dispatcher.
set -euo pipefail
export DATABASE_URL="${DATABASE_URL:-postgres://ever_now:ever_now@localhost:55440/ever_now}"
API_PORT="${API_PORT:-8990}"
WEB_PORT="${WEB_PORT:-8991}"

cargo build -p ever-now-api -p ever-now-worker
(cd apps/web && pnpm run build)

# Run COPIES, never target/debug itself: Windows locks a running exe, so a stack running the
# real build artefacts blocks every later `cargo build`/`cargo test`/preflight with
# "Access is denied" until somebody kills the stack. Copies keep the target dir rebuildable.
EXE=""
[ -f target/debug/ever-now-api.exe ] && EXE=".exe"
mkdir -p target/stack-run
cp "target/debug/ever-now-api$EXE" "target/debug/ever-now-worker$EXE" target/stack-run/

# Dev conveniences, local stack only: the magic-link mailbox window and the web origin links
# land on. Nothing deployed sets these.
# EVER_NOW_BIND is not decoration: with the dev-mail door open the server REFUSES to boot on any
# address a stranger could reach, because that door hands out raw magic-link tokens and reads any
# address's mailbox. Loopback is what makes it legal, and saying so here is the price.
# EVER_NOW_MODERATION_ALLOW_ALL rides the same leash and for the same reason: without an
# OPENROUTER_API_KEY the D85 screen holds EVERY submission (correctly — fail-closed), which would
# make a local stack look broken. It installs a screen that passes everything, and the server
# likewise refuses to boot with it set on any address a stranger could reach.
PORT="$API_PORT" EVER_NOW_BIND=127.0.0.1 EVER_NOW_DEV_MAIL=1 EVER_NOW_MODERATION_ALLOW_ALL=1 EVER_NOW_WEB_URL="http://127.0.0.1:$WEB_PORT" "./target/stack-run/ever-now-api$EXE" &
API_PID=$!
# The worker refuses to boot on an implicit payment rail (D77/spec 008), so the local stack names
# the demo one, as compose and the e2e stack do. Overridable for a stack wired to a real provider.
EVER_NOW_RAIL="${EVER_NOW_RAIL:-fake}" EVER_NOW_DEMO_MODE="${EVER_NOW_DEMO_MODE:-1}" "./target/stack-run/ever-now-worker$EXE" &
WORKER_PID=$!
(cd apps/web && EVER_NOW_API_URL="http://127.0.0.1:$API_PORT" PORT="$WEB_PORT" node serve.mjs) &
WEB_PID=$!

trap 'kill "$API_PID" "$WORKER_PID" "$WEB_PID" 2>/dev/null || true' EXIT INT TERM
echo "stack up: api http://127.0.0.1:$API_PORT · web http://127.0.0.1:$WEB_PORT (Ctrl-C stops all)"
wait
