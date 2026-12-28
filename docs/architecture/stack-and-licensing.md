# Stack and licensing

## The ruled stack

| Layer | Choice | Why / status |
|---|---|---|
| Backend | **Rust** — axum 0.8, tokio 1, tower(-http), hyper 1 | The same stack as Ever's own earlier code (D21.2); versions in [`Cargo.toml`](../../Cargo.toml) |
| Persistence | **Postgres** via sqlx 0.9 (runtime-tokio, tls-rustls) | One transactional database for the ledger, the auctions and the outbox |
| API docs | utoipa 5 + utoipa-axum | The API description is generated from the handlers |
| Money arithmetic | `i64` minor units + `rust_decimal` | `f64` never touches money (constitution III) |
| Real-time | SSE on axum; `tokio-tungstenite` 0.28 for WebSockets | WebSockets are deliberately unbuilt — see [realtime.md](realtime.md) |
| Frontend | **TypeScript** — SolidJS / SolidStart, shadcn-solid over Kobalte + Tailwind | D20 constrains the data layer |
| FE tooling | pnpm + turbo + biome + vitest + esbuild | [`package.json`](../../package.json), [`turbo.json`](../../turbo.json), [`biome.json`](../../biome.json) |
| Toolchain | Rust **1.98**, edition 2024, pinned in [`rust-toolchain.toml`](../../rust-toolchain.toml) | Current stable |
| Lints | `unwrap_used = deny`, `print_stdout/stderr = deny`, `unsafe_code = forbid`; `unbounded_channel` banned in [`clippy.toml`](../../clippy.toml) | Both load-bearing bans are control-verified: a temporary `unwrap()` and a temporary `unbounded_channel()` both fail the lint |

**The release profile keeps `panic = "unwind"`.** With `abort`, one panicking handler kills the
process and drops every open SSE stream on the node plus in-flight payment calls; unwinding is also
what makes `tower_http::catch_panic` work. A `dist` profile with `panic = "abort"` exists for when
binary size matters ([`Cargo.toml`](../../Cargo.toml), profiles section).

## Our own licence: Apache-2.0 (D121)

**Ever Now's own code is Apache-2.0** (ruling D121; spec 035 Part A). The artefacts:

- [`LICENSE`](../../LICENSE) — the unmodified Apache License 2.0 text (sha256 `cfc7749b…3d30`, the
  apache.org file).
- [`NOTICE`](../../NOTICE) — "Copyright 2026 Ever Co. LTD and contributors", the trademark sentence, and the bundled third-party works with their licences.
- [`TRADEMARKS.md`](../../TRADEMARKS.md) — "Ever Now" and its marks are not licensed (D73,
  Apache-2.0 §6); a public self-hosted deployment uses its own name (`EVER_NOW_BRAND_NAME`).
- `Cargo.toml` `[workspace.package]` `license = "Apache-2.0"`, `repository =
  "https://github.com/ever-co/now"`; every `package.json` `"license": "Apache-2.0"`. Nothing is
  published: `publish = false` and `"private": true` stay.
- `SPDX-License-Identifier: Apache-2.0` in the first comment block of every first-party source file
  under `crates/ apps/ packages/ tools/ deploy/` — enforced by `tools/check-spdx.mjs`, which excludes
  the migrations applied before the relicence (D70: sqlx checksums the whole file) by a frozen list.
- Container images carry `LICENSE`, `NOTICE` and a generated `THIRD-PARTY-NOTICES.txt`
  (`tools/gen-third-party-notices.mjs`, FR-012).
- Contributions are inbound = outbound under Apache-2.0 §5, no CLA (OP-035-2,
  [`CONTRIBUTING.md`](../../CONTRIBUTING.md)).

Our own crates are checked against the same allow-list as everything else
(`private = { ignore = false }` in `deny.toml`), so a member crate that loses its
`license.workspace = true` fails `cargo deny`.

## The dependency rule (D21.3, constitution II) — unchanged by D121

Every **third-party** dependency must be **MIT or Apache-2.0**. No AGPL/GPL/SSPL/BSL or
source-available code anywhere in the product path — a copyleft dependency would force a different
licence onto our Apache-2.0 code and onto every copy of it (Ever Ops reuses our crates, D121 §5).
Prefer the best existing OSS crate over writing our own; writing our own needs a stated reason.

Enforcement is two gates with one allow-list, both run in `tools/preflight.sh` and CI:

- **Rust:** [`deny.toml`](../../deny.toml) (`cargo deny check licenses bans sources`).
- **JavaScript:** [`tools/check-js-licences.mjs`](../../tools/check-js-licences.mjs) over the pnpm
  lockfile's resolved packages (licences read from the installed manifests). Its self-test reads
  `deny.toml` and fails if the two allow-lists drift (spec 035 FR-006).

The shape of both is itself policy:

- **The allow-list IS the policy** — MIT, Apache-2.0 (+LLVM-exception), plus BSD/ISC/Zlib/
  Unicode-3.0/Unlicense as MIT-equivalents. Anything unlisted stops the line.
- **Per-package exceptions name ONE package**, never a licence. Rust: `webpki-roots`
  (CDLA-Permissive-2.0 — Mozilla's CA root store, data not code), reached through rustls. ⚠️
  Recorded in `deny.toml` as a deliberate narrowing of D21.3 **awaiting ratification**.
  JavaScript (each with its reason in the tool): `axe-core`, `@axe-core/playwright` (MPL-2.0,
  dev-only under D69, verified outside the production closure); `lightningcss` and its platform
  binaries (MPL-2.0, Vite's CSS minifier — in the production closure through `@solidjs/start` →
  `vite`, an open D69 item); `caniuse-lite` (CC-BY-4.0, data); `tslib` (0BSD);
  `dejavu-fonts-ttf` (font data, dev-only); `@solidjs/start` (declares no licence; ships MIT).
- `openssl`/`openssl-sys` are banned outright: rustls only, one TLS stack.
- The `resvg` landmine is why this file exists as a gate: before 0.45 it is **MPL-2.0**, and only
  0.45 and later are Apache/MIT
  (`crates/plugins/share` carries the reminder in its member comment).

## Provenance (spec 035 FR-007)

Part of the code was first written in Ever's own earlier code, which has the same copyright holder as
this repository (see [`NOTICE`](../../NOTICE)); D63 permits reusing it here. Works by other people
are listed below, with their licences.

### Third-party works inside the tree

| What | Where | Licence | Notice |
|---|---|---|---|
| DejaVu Sans, DejaVu Sans Bold (OG-card text) | `crates/plugins/share/assets/*.ttf` | Bitstream Vera Fonts licence; DejaVu changes public domain | `crates/plugins/share/assets/LICENSE-DejaVu.txt`, `NOTICE` |
| Geist Sans, Geist Mono (latin subsets) | `apps/web/public/fonts/*.woff2` | SIL OFL 1.1, Copyright 2024 The Geist Project Authors | `apps/web/public/fonts/LICENSE-Geist.txt`, `NOTICE` |
| Icon path data | `apps/web/src/ui/line-icon.tsx` | ISC (Lucide), with Feather-derived icons MIT | `apps/web/src/ui/LICENSE-Lucide.txt`, the file's own SPDX line `Apache-2.0 AND ISC AND MIT`, `NOTICE` |

Third-party *packages* are listed, with their licences, in the `THIRD-PARTY-NOTICES.txt` each image
carries.

## D69 — MPL-2.0 for build and test tooling only

Read literally, "MIT + Apache-2.0 only" reds the licence gate on the tooling that enforces the
other rules — the accessibility checker D23 requires (axe-core) is MPL-2.0. D69 permits MPL-2.0
for **dev- and build-dependencies only, never the shipped product path**, enforced as **two
separate `cargo deny` profiles** rather than one list with an asterisk (an exception list is where
things accumulate; a second profile makes "is this in the product?" the deciding question).
AGPL/GPL/SSPL/BSL stay banned everywhere, tooling included.

On the Rust side, [`deny.toml`](../../deny.toml) is a single profile with no MPL entry: no Rust
tool needs one, and the second profile is added with the first that does. On the JavaScript side
the licence gate implements it per package: an exception marked `devOnly` is proven to be outside
the production closure, so `axe-core` passes and the same exception on a production package
fails.

## D63 — reusing Ever's own earlier code

Ever's own earlier code has the same copyright holder as this repository, and D63 rules that it may be
reused in Ever Now and adapted. The permission is the copyright holder's to grant, not a
contributor's to assume. `cargo deny` still gates the transitive licences of anything copied, and a
file that is substantially derived says so.

## D67 — `async-stripe` release candidate, pinned, behind the trait

The payment SDK will be **`async-stripe 1.0.0-rc.x`, pinned to an exact version** (no `^`, no
`~`), behind the `ever-now-payments-api` plugin trait — rather than stable `0.41.0`, which drags
`hyper 0.14` into a `hyper 1.9` binary: two TLS stacks and double the audit surface, *in the money
path*. The trait bounds the blast radius of a bad rc to one plugin; an upgrade is a deliberate
change with its own test pass, never a lockfile refresh. If the rc line is abandoned upstream, the
recorded fallback is the stable client plus an accepted, documented duplicate HTTP stack.

`Cargo.toml` pins `async-stripe = "=1.0.0-rc.8"` (`rustls-tls-webpki-roots`, `rustls-ring`, no
default features), used only by `crates/plugins/payments-stripe`; no Stripe type crosses the
trait.

## Sources

- [`Cargo.toml`](../../Cargo.toml) — workspace deps, lints, profiles; [`deny.toml`](../../deny.toml); [`rust-toolchain.toml`](../../rust-toolchain.toml); [`clippy.toml`](../../clippy.toml)
- [`.specify/memory/constitution.md`](../../.specify/memory/constitution.md) — principle II; Additional Constraints
- [`specs/035-apache-self-host/spec.md`](../../specs/035-apache-self-host/spec.md) — FR-001…FR-012; ruling D121
