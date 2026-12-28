# The backend crate map

One paragraph per crate, in tier order, from [`Cargo.toml`](../../Cargo.toml)'s members list.
**"Stub" means scaffolded by `tools/gen-crate-stubs.sh`** — a doc-comment header and nothing else,
deliberately, so the workspace compiles green before behaviour lands. Do not infer capability
from a stub's description; that is the drift constitution principle X forbids.

## T0 — foundation

**`crates/core` (`ever-now-core`)** — the domain vocabulary every tier shares: `Money` and `Currency`
(`money.rs`), the event envelope (`event.rs`), `EverNowError` (`error.rs`), `Principal`
(`principal.rs`), the slot model (`slot.rs`: `SlotDuration`, `SlotPreset` ladder, `Rate`,
`MinimumSale` — D50/D53/D55 live here as types), and the port traits (`ports.rs`: `Clock`,
`OutboxSource`, `PendingEvent`, `JobSpec`, **`MoneyCommand`**, **`FeePolicy`**). Depends on
third-party crates only; deliberately contains no database driver, HTTP router or async runtime —
asserted by a test and by `tools/check-core-purity.mjs`, because the property is easy to lose by
accident (one convenient `sqlx::FromRow` derive) and expensive to recover.

**`crates/test-utils` (`ever-now-test-utils`)** — fixtures, the deterministic test clock, fake ports.
**Stub.**

## T1 — contracts (deliberately below ledger/auth)

**`crates/plugin-api` (`ever-now-plugin-api`)** — the plugin contract: `Plugin` trait and lifecycle,
`PluginContext`, `PluginManifest`/`PluginId`/`ServiceId`/`Capability`, `Effect`/`Effects`,
`Migration`/`MigrationSet`, and the `Registry`/`Registrar` with capability-checked contributions.
Built and tested. Depends only on `ever-now-core` today (D71 permits adding `ever-now-ledger`; not yet
taken). Full treatment in [plugin-system.md](plugin-system.md).

**`crates/contracts/payments` (`ever-now-payments-api`)** — the payment-provider seam that makes the
gateway swappable (D21); the trait D67's pinned `async-stripe` rc will sit behind. **Stub.**

**`crates/contracts/notifier` (`ever-now-notifier-api`)** — the notification-delivery contract
(D13): `MailDelivery` (one `send`, a `min_interval` for the provider's rate limit), `OutboundMail`
(a `mail_outbox` row, whose id is the provider-side idempotency key), `DeliveryReceipt`, and the
three-way `DeliveryError` the drain acts on: `Retry` (the provider's problem, back off),
`Permanent` (this mail's problem, stop the row), `Halt` (the **caller** refused — a revoked key, a
spent quota — stop the pass, charge no row, hold the queue). Built and tested; Resend is the first
provider behind it, Novu and anything after it would be the next.

**`crates/contracts/model-gateway` (`ever-now-model-gateway-api`)** — model-gateway contract
(OpenRouter and anything after it). `ModelGateway::chat` plus a **classified**
`GatewayError` — timeout, transport, 5xx, 4xx, rate-limited, parse, unconfigured — because the
moderation gate reports which one held a submission, and a stringly-typed error would make a
provider outage and a bad API key look the same. Deliberately NOT `#[non_exhaustive]`: the
moderation contract classifies every variant into a hold, and a new failure mode must break that
match rather than fall into a wildcard.

**`crates/contracts/storage` (`ever-now-storage-api`)** — object-storage contract (S3 and the
self-host filesystem default). **Built.** `ObjectKey` (validated on construction against traversal
— no `..` segment, no absolute path, no backslash, no `%`), `MediaKind::sniff` (magic bytes; the
declared content type is not an input), `MediaPolicy` (an allowlist and a byte cap, stated by the
caller because *which* formats and *how many* bytes are a product decision), and the `ObjectStore`
trait. `put` takes the policy rather than trusting its caller — a store that can be handed
unchecked bytes acquires a second call site that forgets the only rule that matters.

**`crates/contracts/moderation` (`ever-now-moderation-api`)** — the AI screen and the policy ruleset
behind one seam (D14, D85, AUP §8.1). Holds **`Verdict::publishes`, the single predicate in the
workspace that decides whether submitted content goes public** — `Pass` and nothing else; fail,
unsure and every screening failure hold (D85 §3's fourth state). `screen_or_hold` returns a
`Verdict` and not a `Result` on purpose: with a `Result`, one `?` would carry a screening failure
past the decision point into an error handler that answers 500, leaving the caller free to retry
into a publish. `Surface` (the screened surfaces), `Category` (named for AUP sections, so a stored
verdict points at published text), `PolicySource` (the seam that keeps `moderation-ai` off
`moderation-policy`, both being T4), and `fake::FixedScreen`.

## T2 — primitives, the un-overridable core

**`crates/db` (`ever-now-db`)** — Postgres access, migrations and the job queue. Owns *how* things are
stored (T0 owns *what* they are). `migrate.rs` is D70's ordered runner (advisory lock,
checksums); `outbox.rs` holds the transactional outbox writer, the **hand-written
`CORE_MIGRATIONS` registry and its guard test**, and `claim_job`/`complete_job`
(`FOR UPDATE SKIP LOCKED`); `outbox_source.rs` adapts the outbox to `ever_now_core::OutboxSource`;
`seed.rs` generates the 100k+ power-law scale corpus (D24). Everything here is tested against
**real Postgres** — advisory locks, `SKIP LOCKED` and transactional DDL are load-bearing and
SQLite has none of them. Invariant: core migrations are immutable once applied, comments included
(`migrations/README.md`).

**`crates/auth` (`ever-now-auth`)** — sessions, magic-link login, capability scopes and the staff
second factor (D12: Rust-native, in-house). `lib.rs` is the identity lifecycle (hashed one-shot
login tokens with a per-address advisory-locked rate limit, sessions, handle claims); `scopes.rs`
is D82's **closed nine-capability vocabulary** and its grant table — there is no `is_staff` bit,
and spec 019 US7 AC2 forbids one; `totp.rs` is RFC 6238 plus the seed's XChaCha20-Poly1305
encryption under a key held **outside** the database (D97 §1 amends D12 in scope: a TOTP seed is
the one secret here that cannot be hashed); `staff.rs` is the state machine — enrol-before-effect,
one code acceptance per time step by compare-and-set, a 12 h staff session, and a seed rewrite that
de-authenticates every session of that account. API keys remain unbuilt.

**`crates/ledger` (`ever-now-ledger`)** — the double-entry money ledger: entries of postings that sum
to zero, append-only (Postgres triggers raise on `UPDATE`/`DELETE`), hash-chained (detection, not
prevention), one currency per entry (deferred constraint trigger), idempotent via the
`ledger_idempotency` claim table. An entry posts inside the caller's transaction alongside the
domain change and outbox row. `tests/integrity.rs` holds the seven control-verified integrity
tests; `tests/throughput.rs` is the measured single-file write ceiling. Full treatment in
[ledger-and-money-path.md](ledger-and-money-path.md).

**`crates/realtime` (`ever-now-realtime`)** — the hub (`hub.rs`: bounded broadcast per topic,
`CHANNEL_CAPACITY = 256`, honest `Delivery::Lagged`), the dispatcher (`dispatcher.rs`: the only
publisher, committed rows only, at-least-once with ULID dedupe), and coalescing (`coalesce.rs`:
`CoalescePolicy`, default collapse-nothing; gauges collapse, records never). Full treatment in
[realtime.md](realtime.md).

## T3 — the host

**`crates/plugin-host` (`ever-now-plugin-host`)** — registry, lifecycle and activation order. Plugins
declare services, never each other; the host resolves a topological start order and boots
all-or-nothing. `apply.rs` is the **only** code that turns a plugin's `Effects` into money moved,
events published and work enqueued — capability check first, all-or-nothing, inside the caller's
transaction, order preserved, never a gateway call. `tests/effects.rs` covers the boundary.

## T4 — plugins (no sibling edges, ever)

The composition root (`crates/api/src/plugins.rs`) registers them; a crate described as a stub
carries a doc header and nothing else.

| Crate | One line |
|---|---|
| `plugins/hello` | The reference plugin — kept forever as the executable example of the contract |
| `plugins/auction` | **The central mechanism (spec 003), built.** Decides who wins a seller's next slot and at what price: the engine, rounds, settlement, the refusal window and the D1 lanes |
| `plugins/ranks` | **Built.** Rank claims and the paid daily boards (spec 006; D34, D48, D54): a seller pays to appear on a tag's board, and the board sorts by what was paid and says so |
| `plugins/activation` | **Built.** The $5 Account Activation SKU (D93): one non-refundable purchase that creates an account |
| `plugins/profiles` | **Built.** The identity card at `now.ever.co/@<handle>` (D45): display name, bio, the kind badge, the capped typed-link list whose ids survive an edit, the click ledger behind `/out/{id}` (`p_profiles.link_click`: one row per COUNTED click, deduplicated per day-scoped visitor hash inside a ten-minute window and capped per link at sixty a minute, with a `HEAD`, a declared prefetch and a self-declared crawler answered from `store::destination` and never recorded — the redirect itself is never refused, D33 §3 — with `clicks` kept as the all-time counter and `store::recent_clicks` deriving the seller's seven-day figure; no address, agent or identity is stored), the avatar object KEY (never a URL — the bytes are the storage provider's), and `version`, bumped by every write the public card shows so every representation can be keyed on it. `verify::mark_verified` is the ONLY writer of `verified_at` (D58) and refuses a proof that does not bind to the link — right seller, right kind, and the link's URL must name the account the proof is for; the evidence stored is the provider's immutable subject id, not the username (018 US4.4) |
| `plugins/tags` | **Built.** Atomic, canonicalised, free-form tags (D7): the canonical slug and the reserved list (`TAG_RESERVED`) |
| `plugins/feedback` | **Built.** Two-sided double-blind feedback (spec 008; D5, D50): after a purchased block ends both parties may review each other, and neither sees the other's review first (`tests/double_blind.rs`) |
| `plugins/assistant` | The embedded assistant (spec 021, D65): its schema, its configuration and its switch, dark by default. It serves no route and calls no model |
| `plugins/wallet` | **Built.** Seller earnings and the withdrawal surface over the D3 payout trust ladder. Ever Now holds no stored value (D2): this plugin stores no money and moves none |
| `plugins/share` | **Built.** What a link to Ever Now looks like where links are unfurled: the OG cards and the seller page's share kit; pins `resvg >= 0.45` (0.44 is MPL-2.0 and banned) |
| `plugins/payments-stripe` | **Built.** Provider #1 for `ever-now-payments-api` (D30, D67): `PaymentRail` and `CheckoutRail` over Stripe |
| `plugins/payments-ever-pay` | **Built.** Ever Pay as a payment provider: `PaymentRail` and `CheckoutRail` |
| `plugins/payments-fake` | **Built.** The in-memory rail — "the seam is not a seam until a second implementation exists" |
| `plugins/notify` | **Built.** Notification fan-out (D13): subscribes to the transactional outbox and writes the catalogue's entries |
| `plugins/notifications-novu` | D13's Novu channel; stub |
| `plugins/webhooks` | **Built.** Outbound webhooks (spec 020 US3): an operator's endpoints and the signed deliveries to them |
| `plugins/gauzy` | **Built.** The Gauzy connector (spec 041, D125): one time feed per seller into the seller's own Gauzy |
| `plugins/mail-resend` | **D13's delivery half, built and tested.** Drains `mail_outbox` through Resend's `POST /emails` over the hyper/rustls stack the Stripe rail already compiles in: one row per transaction under `FOR UPDATE SKIP LOCKED`, `Idempotency-Key` = `EVER_NOW_MAIL_IDEMPOTENCY_SCOPE` + the row id, `sent_at` set with the outcome (through core's `mark_mail_sent`, at the wall clock), retries on the shared backoff ladder measured from the provider's answer, given up loudly after `MAX_ATTEMPTS` — or unsent past `MAX_AGE` (a day) — into its own `p_mail_resend.delivery` table, and **halted** (pass stopped, row uncharged, queue held `PROVIDER_HOLD`) when the provider refuses the caller's key or quota. The worker runs the drain on its own task beside the money loop, re-emits the given-up count, builds the provider from `EVER_NOW_MAIL_PROVIDER` / `RESEND_API_KEY` / `EVER_NOW_MAIL_FROM` / `EVER_NOW_MAIL_IDEMPOTENCY_SCOPE`, and refuses to boot on `resend` without the key or the scope; `none` (the default) warns once and sends nothing |
| `plugins/model-openrouter` | The model gateway. The workspace's only outbound HTTP client (`reqwest`, rustls, `default-features = false` — `openssl` is banned by name). Sends `provider.data_collection=deny` + `zdr=true`; **`require_parameters` is deliberately absent** — a live call proved it makes the model unroutable and would hold 100% of submissions (`crates/api/tests/live_openrouter.rs`) |
| `plugins/storage-fs` | **Built.** The self-host default and the reason the storage seam is real rather than declared: one directory, one file per key, atomic replace through a temp file and a rename, the sniffed kind recorded beside the object so a read never re-guesses it, and a second containment check (`canonicalize` the resolved parent against the root) on top of `ObjectKey`'s own validation — because the caller on the other side is an HTTP handler holding a stranger's upload. `crates/plugins/storage-fs/tests/avatar.rs` carries the round trip, the sniff refusal, the cap on both sides, the traversal cases and the overwrite |
| `plugins/storage-s3` | **Built.** The same storage contract over S3-compatible object storage |
| `plugins/moderation-ai` | D14/D85's engine: `AiScreen` over an **injected** `ModelGateway` + `PolicySource`, and the `p_moderation` schema (`submission` by value + digest, `screen`, `review`). Every path out returns a `Verdict`; there is no `Result` to `?` past |
| `plugins/moderation-policy` | The AUP rendered as the cached instruction prefix, the category map, and **the embargo list as configuration** (`EVER_NOW_EMBARGOED_REGIONS`, validated) — AUP §3.9 follows the law as it changes, so a release-gated sanctions list is a compliance defect. Ships the list, **not** the geo-block |
| `plugins/risk` | D10's counted-hours allocation (`board_hours`: one buyer contributes at most half of a seller's board position); linkage lives elsewhere |

## T5 — binaries

**`crates/api` (`ever-now-api`)** — the axum server binary and **the composition root**: the only
crate that knows which plugins exist (`plugins.rs` — `build_host()`, one line per plugin, plus the
standing tests that a no-plugin build still starts and that stop withdraws every surface).
`board.rs` is the tag-board endpoint — **scaffolding, labelled as such**: it reads the `seed_*`
corpus tables directly so the frontend has real data at real scale, and is deleted when
`ever-now-plugin-ranks` lands. `sse.rs` is `/rt/sse` (250 ms coalesced flush, the three load-bearing
headers). `tests/http.rs` exercises the served surface. `staff.rs` is the **capability gate**:
`require_scope` (five checks, denials audited), the weaker `require_scope_grant` that admits only
the 2FA routes and the desk's own status page, and the `AuthorisedAction` obligation — a non-`Clone`,
`#[must_use]` witness whose only consumer writes the `staff_audit` row **inside the action's own
transaction**, so an action and its record commit together or not at all (spec 019 US7 AC4). The
router it exposes is nested at `/v1/staff` **only when `EVER_NOW_TOTP_KEY` parses**; without it every
staff path is a `404`.

**`crates/worker` (`ever-now-worker`)** — the job/outbox-dispatcher binary (same image, second bin).
**Stub.** The dispatcher logic it will run exists in `ever-now-realtime::dispatcher`.

**`crates/cli` (`ever-now-admin`)** — operational commands sharing the server's own crates so they
cannot drift: `migrate` (core + enabled plugins) and `seed` (the D24 corpus; invoked first by
`tools/measure.mjs`) are implemented; `healthcheck | openapi | plugins dump | verify-ledger` are
the declared surface, arriving with the tiers they inspect. `moderation-smoke` is the post-deploy
check spec 021 FR124 requires after every model-gateway change, run in each environment's API pod
(see [`trust-and-operations.md`](trust-and-operations.md) §4.9).

## T6

**`crates/integration-tests`** — cross-crate wiring proof against real Postgres; nothing depends
on it. `tests/outbox_to_subscriber.rs` proves outbox → dispatcher → hub delivery end to end (it can
fail under `cargo test --workspace` when another binary seeds the shared database; see
[ledger-and-money-path.md](ledger-and-money-path.md#known-gaps)).

## Sources

- [`Cargo.toml`](../../Cargo.toml) — the member list and tier comments this page follows
- Crate doc-headers under [`crates/`](../../crates/) — each `lib.rs`/`main.rs` opening comment (read them; they are the per-crate law)
- [`crates/api/src/plugins.rs`](../../crates/api/src/plugins.rs) — the composition root and its standing tests
- [plugin-system.md](plugin-system.md), [ledger-and-money-path.md](ledger-and-money-path.md), [realtime.md](realtime.md) — the deep dives this map points into
