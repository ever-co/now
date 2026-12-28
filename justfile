# Common tasks. `just` with no argument lists them.
default:
    @just --list

# Everything CI runs. The pre-push hook calls this.
preflight:
    @bash tools/preflight.sh

# Install the pre-push hook for this clone.
hooks:
    git config core.hooksPath tools/git-hooks
    @echo "pre-push hook installed"

# Start the local Postgres.
db:
    docker compose up -d postgres

# Build the 100k+ performance corpus and measure the board queries against it.
scale:
    EVER_NOW_SCALE=1 cargo test -p ever-now-db --test scale -- --nocapture --test-threads=1

# Seed the corpus, start the stack, assert the SSR contract, then run Lighthouse.
measure:
    @node tools/measure.mjs

# Serve the built web app against a running API, then assert the SSR contract.
ssr-check:
    @node apps/web/ssr-check.mjs http://127.0.0.1:3000/tag/tag-000000

# Licence, ban and source policy.
deny:
    cargo deny check licenses bans sources

fmt:
    cargo fmt --all
    pnpm exec biome format --write .

# Run the full local stack: API on 8990, worker, web on 8991. Ctrl-C stops all three.
stack:
    @bash tools/run-stack.sh

# The whole verification ladder: workspace tests, web unit tests, then the browser e2e suite
# (which boots its own stack on 8890/8891). This is "is everything actually working?".
verify:
    cargo test --workspace
    cd apps/web && pnpm vitest run
    cd apps/web && pnpm exec playwright test
