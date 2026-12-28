# syntax=docker/dockerfile:1
# =============================================================================
#  Ever Now — the Rust services. ONE Dockerfile, two runtime targets:
#
#    docker build -f deploy/docker/rust/Dockerfile --target api    -t ever-now-api    .
#    docker build -f deploy/docker/rust/Dockerfile --target worker -t ever-now-worker .
#
#  Both targets come out of the SAME builder stage, which compiles all three binaries in one
#  `cargo build`. That is the point of sharing a file: the dependency graph — sqlx, axum, resvg,
#  the expensive part — is compiled once and cached once, and the two images differ only in
#  which binary is the entrypoint. `ever-now-admin` ships in both, because seeding, migrating and
#  `verify-ledger` happen wherever an operator has a shell, and that is either image.
#
#  Build from the repository ROOT: the context is the workspace, not this directory.
# =============================================================================

# ── toolchain ────────────────────────────────────────────────────────────────
# cargo-chef's image is the official rust:<version>-bookworm plus the `cargo chef` binary, so
# one tag pins both the Rust release and the chef release. rust-toolchain.toml says `1.98`, the
# floating patch series; the image tag says the same, so the two agree by construction.
FROM lukemathwalker/cargo-chef:0.1.78-rust-1.98-bookworm AS chef
WORKDIR /app
# Without this, rustup reads rust-toolchain.toml, sees a channel NAMED `1.98`, and installs a
# second toolchain under that name beside the `1.98.0` the image already carries — some 400 MB
# and a network round trip on every cold build, for the same release. RUST_VERSION is the
# official image's own record of what it installed, so this pins the build to exactly that.
ENV RUSTUP_TOOLCHAIN=$RUST_VERSION

# ── planner: the dependency recipe ───────────────────────────────────────────
# Only the workspace's Rust inputs are copied, so a change to the web app or the docs cannot
# invalidate a Rust layer. The recipe is a digest of the manifests and the lockfile; while those
# stand still, the `cook` layer below is a cache hit even when every source file changed.
FROM chef AS planner
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY .cargo .cargo
COPY crates crates
RUN cargo chef prepare --recipe-path recipe.json

# ── builder ──────────────────────────────────────────────────────────────────
FROM chef AS builder
COPY --from=planner /app/recipe.json recipe.json
# Dependencies only, release profile, scoped to the three binaries' graphs — the same package set
# the final build names, so the cache is neither wider (async-stripe belongs to a plugin neither
# binary links) nor narrower than what gets built. `--locked` is the same rule as CI: a lockfile
# that would change is a build that must fail, not silently drift.
RUN cargo chef cook --release --locked --recipe-path recipe.json \
    -p ever-now-api -p ever-now-worker -p ever-now-admin
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY .cargo .cargo
COPY crates crates
# The event schemas (spec 033): the webhooks plugin embeds `contracts/events/*.schema.json` so the
# OpenAPI document serves the bytes the repository publishes. Copied after the cook, like the
# sources, so a schema edit never invalidates the dependency layer.
COPY contracts contracts
# The release profile in Cargo.toml already strips symbols and keeps `panic = "unwind"` — the
# latter deliberately, so one panicking handler cannot take every open SSE stream with it.
RUN cargo build --release --locked -p ever-now-api -p ever-now-worker -p ever-now-admin \
    && ls -l target/release/ever-now-api target/release/ever-now-worker target/release/ever-now-admin

# ── third-party notices (spec 035 FR-012) ────────────────────────────────────
# The binaries link ~300 third-party crates, and the image redistributes them: Apache-2.0 §4(d)
# asks for their NOTICE files and MIT/BSD/ISC for their licence texts. Generated HERE, from the
# exact dependency graph this builder compiled — the normal-dependency closure of the three
# binaries for this platform, never a committed list that drifts from the lockfile. A stage of its
# own, so Debian's `nodejs` (the generator is plain Node 18) never reaches the runtime image, and
# `cargo metadata` may fetch the manifests of workspace crates no binary links without touching
# the builder's cache.
FROM builder AS notices
RUN apt-get update \
    && apt-get install -y --no-install-recommends nodejs \
    && rm -rf /var/lib/apt/lists/*
COPY tools/gen-third-party-notices.mjs tools/gen-third-party-notices.mjs
RUN cargo metadata --format-version 1 --locked \
        --filter-platform "$(rustc -vV | sed -n 's/^host: //p')" > /tmp/cargo-metadata.json \
    && node tools/gen-third-party-notices.mjs --title "ever-now-api, ever-now-worker, ever-now-admin" \
        --cargo-metadata /tmp/cargo-metadata.json --roots ever-now-api,ever-now-worker,ever-now-admin \
        --assets rust --root /app --out /app/THIRD-PARTY-NOTICES.txt

# ── runtime base ─────────────────────────────────────────────────────────────
# bookworm-slim rather than distroless: operators expect a shell for `kubectl exec` — seeding,
# `ever-now-admin verify-ledger` — and the ~30 MB it costs buys that. ca-certificates because the
# worker will one day talk to a real payment rail over TLS, and a root store that is missing only
# when money is involved is the wrong thing to discover in production.
FROM debian:bookworm-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system --gid 10001 ever_now \
    && useradd --system --uid 10001 --gid ever_now --home-dir /app --shell /usr/sbin/nologin ever_now
WORKDIR /app
COPY --from=builder /app/target/release/ever-now-admin /usr/local/bin/ever-now-admin
# The command's earlier name, kept so existing scripts and `kubectl exec` lines still run.
RUN ln -s ever-now-admin /usr/local/bin/ever-now-cli
# What the image is licensed under and what it redistributes (spec 035 FR-012, D121): our
# LICENSE and NOTICE, and the generated notices for every third-party crate inside the binaries.
COPY LICENSE NOTICE ./
COPY --from=notices /app/THIRD-PARTY-NOTICES.txt ./
LABEL org.opencontainers.image.licenses="Apache-2.0" \
      org.opencontainers.image.source="https://github.com/ever-co/now"
USER ever_now
# Both binaries shut down on SIGINT (`tokio::signal::ctrl_c`) and on nothing else. As PID 1 a
# process gets no default signal disposition from the kernel, so the SIGTERM that `docker stop`
# and a Kubernetes pod deletion send would be ignored until the SIGKILL that follows it — every
# open SSE stream dropped mid-frame, every in-flight rail call cut. Sending the signal the process
# actually handles is what makes shutdown graceful; both runtimes honour this field.
STOPSIGNAL SIGINT

# ── api ──────────────────────────────────────────────────────────────────────
# Reads PORT (8080), EVER_NOW_BIND (0.0.0.0), DATABASE_URL, EVER_NOW_WEB_URL, EVER_NOW_RAIL,
# EVER_NOW_PLATFORM_ENTITY, EVER_NOW_REQUIRE_AUTH. Never EVER_NOW_DEV_MAIL: with that flag the server refuses
# any bind but loopback, by design, and an image is not loopback.
FROM runtime AS api
COPY --from=builder /app/target/release/ever-now-api /usr/local/bin/ever-now-api
ENV PORT=8080
EXPOSE 8080
ENTRYPOINT ["ever-now-api"]

# ── worker ───────────────────────────────────────────────────────────────────
# Reads DATABASE_URL, EVER_NOW_RAIL, EVER_NOW_DEMO_MODE, EVER_NOW_PLATFORM_ENTITY, EVER_NOW_WEB_URL. Refuses to
# boot on any rail it cannot name (see crates/worker/src/main.rs) — that refusal is the feature.
FROM runtime AS worker
COPY --from=builder /app/target/release/ever-now-worker /usr/local/bin/ever-now-worker
ENTRYPOINT ["ever-now-worker"]
