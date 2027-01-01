// SPDX-License-Identifier: Apache-2.0
//! `ever-now-api` — the HTTP surface and the composition root.
//!
//! This is the only crate that knows which plugins exist. Everything below it sees a contract; the
//! decision about *which* implementations satisfy that contract is made here and nowhere else,
//! which is what makes swapping a payment provider or disabling a page a change to one file.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod activity;
pub mod auth;
pub mod avatars;
pub mod board;
pub mod board_filter;
pub mod boards;
pub mod checkout;
pub mod claims;
pub mod db_recovery;
pub mod deactivate_seller;
pub mod earned_pool;
pub mod etag;
pub mod feedback;
pub mod fees;
pub mod gauzy;
pub mod handoff;
pub mod keys;
pub mod market;
pub mod mcp;
pub mod meter;
pub mod moderation;
pub mod my;
pub mod og;
pub mod openapi;
pub(crate) mod operated;
pub mod payouts;
pub mod plugins;
pub mod problem;
pub mod profiles;
pub mod providers;
pub mod purchases;
pub mod recheck;
pub mod relay;
pub mod rename_seller;
pub mod roster;
pub mod search;
pub mod seller_kind;
pub mod seller_workspace;
pub mod sellers;
pub mod settings;
pub mod sign_in;
pub mod slots;
pub mod sse;
pub mod staff;
pub mod staff_moderation;
pub mod staff_ops;
pub mod staging;
pub(crate) mod team_members;
pub mod trials;
pub mod wallet;
pub mod webhook_desk;
pub mod webhooks;

use axum::{
    Router,
    http::StatusCode,
    routing::{get, patch, post, put},
};
use ever_now_plugin_host::MoneyScope;
use ever_now_realtime::Hub;
use tower_http::set_header::SetResponseHeaderLayer;

/// Everything a handler needs.
#[derive(Clone)]
pub struct AppState {
    /// The live fan-out hub.
    pub hub: Hub,
    /// The database, when one is configured.
    ///
    /// Optional so the server — and its HTTP tests — can run without Postgres. Liveness, version
    /// and the live stream do not need it; a handler that does returns 503 rather than the process
    /// refusing to start.
    pub pool: Option<sqlx::PgPool>,
    /// The build this process is running, reported by `/healthz/version`.
    pub version: &'static str,
    /// The money context in force: fee policy, merchant of record, rail (D66/D72).
    /// Configuration read once at boot; stored on every ledger entry it produces.
    pub money_scope: MoneyScope,
    /// The WEB origin magic links land on (`EVER_NOW_WEB_URL`) — the cookie can only be set there.
    pub web_url: String,
    /// The dev-mail door (`EVER_NOW_DEV_MAIL=1`): local flows read the outbox instead of running
    /// SMTP. Read ONCE at boot, so a deployment cannot drift into it at runtime.
    pub dev_mail: bool,
    /// The object store pictures live in, when a deployment configured one.
    ///
    /// `Option` for the same reason `pool` is: the server — and its HTTP tests — must boot
    /// without one, and a route that needs it answers `503` rather than the process refusing to
    /// start. Which provider is behind the trait object is decided in `main`, and nothing below
    /// this line knows (D21).
    pub storage: Option<std::sync::Arc<dyn ever_now_storage_api::ObjectStore>>,
    /// The Connect-to-verify OAuth app, when this deployment has one (D58, spec 018 US4).
    ///
    /// `None` is the honest and the default state: verification is off, and every start refuses
    /// and says so. There is deliberately no local stub that "succeeds" — a badge nobody earned
    /// is the exact thing D58 exists to prevent. Read ONCE at boot, like every other posture.
    pub github_connect: Option<ever_now_plugin_profiles::verify::ConnectConfig>,
    /// The auth gate (`EVER_NOW_REQUIRE_AUTH=1`): every body-supplied identity lane is closed, so a
    /// money action must carry a live session or answer `401`. Read ONCE at boot for the same
    /// reason as `dev_mail`, and it matters more here: a deployment that could drift into — or
    /// out of — this at runtime would make "the anonymous lanes are shut" a claim nobody can
    /// check from outside the process. D77 makes the launch posture mandatory; the binary refuses
    /// every explicit value except `1`, while tests keep the open posture as a known-bad
    /// control.
    pub require_auth: bool,
    /// The ADMIN origin (`EVER_NOW_ADMIN_URL`), where staff magic links land (D26 §1–2: own origin,
    /// own router — not public routes with a scope check bolted on).
    pub admin_url: String,
    /// The key that encrypts TOTP seeds at rest (D97 §1), read ONCE at boot.
    ///
    /// `None` is a closed door, not a degraded mode: the whole `/v1/staff` router is left
    /// unmounted and every staff path answers `404`. A deployment that cannot verify a second
    /// factor must not serve a surface that depends on one, which is the same reachability-tied
    /// posture that already governs the dev-mail door.
    pub totp_key: Option<std::sync::Arc<ever_now_auth::SeedKey>>,
    /// The pre-publication moderation screen (D85, AUP §8.1).
    ///
    /// `None` **holds every submission**, which is the same behaviour as an outage and is
    /// deliberately the same code path: `screen_or_hold(None, …)` returns
    /// `Unavailable { Unconfigured }`, and `Verdict::publishes` refuses it. A deployment without an
    /// `OPENROUTER_API_KEY` does not publish; it queues. That is fail-closed, and it is why this is
    /// an `Option` rather than a screen that says yes when it cannot ask.
    pub screen: Option<std::sync::Arc<dyn ever_now_moderation_api::ModerationScreen>>,
    /// The rendered policy version stamped on every screen row this build writes.
    pub policy_version: Option<String>,
    /// The checkout rail and its persistence, when this deployment has one.
    ///
    /// `None` under the fake rail outside demo mode, and then every checkout route answers `503`
    /// rather than pretending. Deliberately optional rather than defaulted: a deployment that
    /// silently fell back to a rail nobody configured would take a card number on behalf of a
    /// merchant of record nobody chose.
    pub checkout: Option<ever_now_checkout::CheckoutDeps>,
    /// Whether a purchase must go through the checkout (`402` on the direct money lanes).
    ///
    /// True under a real rail, false under the demo fake. The direct lanes book a `Hold` with no
    /// payment behind it, which the worker would have to authorise off-session against a saved
    /// instrument — and at launch nobody has one, so the movement would park and the buyer would
    /// never hear about it. Answering `402` with the checkout's address is the honest refusal.
    ///
    /// Read ONCE at boot from the same decision that built the rail, for the same reason
    /// `require_auth` is: whether a browser can book a bid without paying must not be something a
    /// deployment can drift into at runtime.
    pub checkout_required: bool,
    /// The global boards' earned sections (D114), cached until earnings move — see
    /// [`earned_pool`]. Shared by every clone of the state, so one process holds one cache.
    pub earned_pools: std::sync::Arc<earned_pool::EarnedPools>,
    /// The Gauzy connector (spec 041), when `EVER_NOW_GAUZY=1` switched it on.
    ///
    /// `None` is the default and means the plugin is OFF: its routes are not mounted and every
    /// `/v1/…/gauzy` path answers `404`, indistinguishable from a route that does not exist
    /// (constitution I). `Some` with no key inside is the dormant posture: the routes answer, and a
    /// connect is refused with a sentence naming `EVER_NOW_GAUZY_SECRET_KEY`.
    pub gauzy: Option<std::sync::Arc<ever_now_plugin_gauzy::Settings>>,
    /// Which sign-in doors this deployment offers (spec 044, `EVER_NOW_SIGN_IN_PROVIDERS`): the
    /// magic link, Ever ID, or both. Read ONCE at boot like every other posture; `main` refuses to
    /// boot on a switch it cannot honour.
    pub sign_in: std::sync::Arc<sign_in::SignIn>,
    /// The origins a checkout's return address may name (spec 043, `EVER_NOW_HANDOFF_RETURN_ORIGINS`):
    /// where a buyer who came from a seller's own front is offered the way back to. Read ONCE at
    /// boot like every other posture; `main` refuses to boot on a list it cannot parse.
    pub handoff_origins: std::sync::Arc<handoff::ReturnOrigins>,
    /// What a trial costs here and its deadlines (spec 040 FR-002, `EVER_NOW_TRIAL_*`). Read ONCE at
    /// boot like every other posture; `main` refuses to boot on a value it cannot honour.
    pub trial_policy: ever_now_plugin_trials::TrialPolicy,
    /// How long a buyer's money-back waits for the seller's last usage reports (spec 039 FR-020,
    /// `EVER_NOW_REFUND_REPORT_WAIT`). Read once at boot, as the trial terms are.
    pub refund_report_wait: time::Duration,
    /// The longest a live stream holds back a `sys.resync` for a gap, each stream choosing its own
    /// moment in `[0, resync_spread)` ([`sse::RESYNC_SPREAD`] unless a test shortens it).
    pub resync_spread: std::time::Duration,
}

impl AppState {
    /// Builds the shared state with no database.
    #[must_use]
    pub fn new(hub: Hub) -> Self {
        // Normalised through the SAME rule the web server applies (spec 016 FR-078), rather
        // than taken verbatim: a value carrying a path, a query or credentials would otherwise
        // reach every magic link this process sends. Same posture as `money_scope` below — this
        // constructor is infallible because tests use it, so a malformed value falls back with a
        // loud error and `main` is where a deployment finds out, by refusing to boot.
        let web_url = ever_now_core::web_origin::resolve_origin(
            std::env::var("EVER_NOW_WEB_URL").ok().as_deref(),
        )
        .unwrap_or_else(|error| {
            tracing::error!(%error, "EVER_NOW_WEB_URL is malformed");
            ever_now_core::web_origin::DEFAULT_ORIGIN.to_owned()
        });
        // The same compromise once more: a switch this constructor cannot honour falls back to the
        // magic link alone — the posture every deployment had before spec 044 — and `main` calls
        // the same parser itself and refuses to boot.
        let sign_in = sign_in::SignIn::from_env(&web_url).unwrap_or_else(|error| {
            tracing::error!(%error, "the sign-in configuration is invalid; offering the magic link only");
            sign_in::SignIn::email_only()
        });
        // And once more: a list this constructor cannot parse falls back to the CLOSED posture —
        // no return origin, so every return address is refused — and `main` calls the same parser
        // itself and refuses to boot.
        let handoff_origins = handoff::ReturnOrigins::from_env().unwrap_or_else(|error| {
            tracing::error!(%error, "the hand-off's return origins are invalid; honouring none");
            handoff::ReturnOrigins::none()
        });
        // The same once more, falling back to the ruled terms (D124).
        let trial_policy = ever_now_plugin_trials::TrialPolicy::from_env(settings::minimum_sale())
            .unwrap_or_else(|error| {
                tracing::error!(%error, "the trial terms are invalid; using the defaults");
                ever_now_plugin_trials::TrialPolicy::defaults()
            });
        let refund_report_wait = purchases::wait_from_env().unwrap_or_else(|error| {
            tracing::error!(%error, "the wait before a money-back is invalid; using an hour");
            purchases::DEFAULT_WAIT
        });
        Self {
            hub,
            pool: None,
            version: env!("CARGO_PKG_VERSION"),
            // D66's entity and the rail are stored on every ledger entry and hashed into it. If the
            // API took `launch_defaults()` while the worker read `EVER_NOW_PLATFORM_ENTITY` and
            // `EVER_NOW_RAIL` from the environment, API-posted and worker-posted entries in one
            // deployment would disagree about the merchant of record and about which rail moved
            // the money, in one hash chain, with nothing afterwards able to say which was right.
            // One function, read by both.
            //
            // A malformed value falls back rather than panicking here because this constructor is
            // infallible and is used by tests; the binary refuses to boot on one, in `main`, which
            // is where a deployment finds out.
            money_scope: MoneyScope::from_env().unwrap_or_else(|error| {
                tracing::error!(%error, "EVER_NOW_RAIL / EVER_NOW_PLATFORM_ENTITY is malformed");
                MoneyScope::launch_defaults()
            }),
            web_url,
            dev_mail: std::env::var("EVER_NOW_DEV_MAIL").is_ok_and(|v| v == "1"),
            // Both default to absent. A deployment turns them on by configuring them, and the
            // routes that need them answer honestly meanwhile — an unconfigured store refuses an
            // upload, and an unconfigured Connect flow refuses to start rather than inventing a
            // verified mark (D58).
            storage: None,
            github_connect: None,
            require_auth: require_auth_from_config(
                std::env::var("EVER_NOW_REQUIRE_AUTH").ok().as_deref(),
            )
            .unwrap_or_else(|error| {
                // This constructor is intentionally infallible for tests. Its fallback must be
                // the closed posture; the binary calls the same parser itself and refuses a bad
                // deployment value before it binds a listener.
                tracing::error!(%error, "invalid authentication posture");
                true
            }),
            admin_url: std::env::var("EVER_NOW_ADMIN_URL")
                .unwrap_or_else(|_| "http://127.0.0.1:8992".to_owned()),
            // Same infallible-constructor compromise as the two above, and the same division of
            // labour: a malformed key here logs and falls back to the CLOSED posture (no staff
            // router at all), while `main` calls the same parser itself and refuses to boot. A
            // deployment that meant to configure a second factor and mistyped the key must not
            // discover it at first enrolment.
            totp_key: ever_now_auth::SeedKey::from_env()
                .unwrap_or_else(|error| {
                    tracing::error!(%error, "EVER_NOW_TOTP_KEY is malformed; the staff surface stays closed");
                    None
                })
                .map(std::sync::Arc::new),
            // The fail-closed default. The composition root installs the real screen; a test
            // installs a double. Nothing publishes through a state that never had one.
            screen: None,
            policy_version: None,
            checkout: None,
            checkout_required: false,
            earned_pools: std::sync::Arc::default(),
            // Off unless the composition root installs it: tests and tools that build a state
            // directly get the plugin-absent build, which is the one constitution I must keep whole.
            gauzy: None,
            sign_in: std::sync::Arc::new(sign_in),
            handoff_origins: std::sync::Arc::new(handoff_origins),
            trial_policy,
            refund_report_wait,
            resync_spread: sse::RESYNC_SPREAD,
        }
    }

    /// Installs the origins a checkout's return address may name (spec 043): the list the
    /// composition root already validated, or a test's own.
    #[must_use]
    pub fn with_handoff_origins(mut self, origins: handoff::ReturnOrigins) -> Self {
        self.handoff_origins = std::sync::Arc::new(origins);
        self
    }

    /// Installs the deployment's trial terms (spec 040): the ones the composition root already
    /// validated, or a test's own.
    #[must_use]
    pub const fn with_trial_policy(mut self, policy: ever_now_plugin_trials::TrialPolicy) -> Self {
        self.trial_policy = policy;
        self
    }

    /// Installs how long a money-back waits for the seller's reports: the value the composition root
    /// already validated, or a test's own.
    #[must_use]
    pub const fn with_refund_report_wait(mut self, wait: time::Duration) -> Self {
        self.refund_report_wait = wait;
        self
    }

    /// Attaches a database.
    #[must_use]
    pub fn with_pool(mut self, pool: sqlx::PgPool) -> Self {
        self.pool = Some(pool);
        self
    }

    /// Attaches the object store pictures live in.
    #[must_use]
    pub fn with_storage(
        mut self,
        store: std::sync::Arc<dyn ever_now_storage_api::ObjectStore>,
    ) -> Self {
        self.storage = Some(store);
        self
    }

    /// Attaches the Connect-to-verify OAuth app, when the deployment has one.
    #[must_use]
    pub fn with_github_connect(
        mut self,
        config: Option<ever_now_plugin_profiles::verify::ConnectConfig>,
    ) -> Self {
        self.github_connect = config;
        self
    }

    /// Installs the scope that the composition root already validated at boot.
    ///
    /// `new` remains convenient for tests, but a server must not validate the environment and
    /// then silently re-read it through another constructor path. Passing the exact value makes
    /// the logged scope and the scope hashed into entries the same object by construction.
    #[must_use]
    pub fn with_money_scope(mut self, scope: MoneyScope) -> Self {
        self.money_scope = scope;
        self
    }

    /// Installs the sign-in doors the composition root already validated (spec 044).
    #[must_use]
    pub fn with_sign_in(mut self, sign_in: sign_in::SignIn) -> Self {
        self.sign_in = std::sync::Arc::new(sign_in);
        self
    }

    /// Installs the authentication posture already validated by the composition root.
    #[must_use]
    pub fn with_require_auth(mut self, require_auth: bool) -> Self {
        self.require_auth = require_auth;
        self
    }

    /// Installs the second-factor key the composition root already validated.
    ///
    /// Passing `None` is meaningful and is the default: it leaves `/v1/staff` unmounted.
    #[must_use]
    pub fn with_totp_key(mut self, key: Option<ever_now_auth::SeedKey>) -> Self {
        self.totp_key = key.map(std::sync::Arc::new);
        self
    }

    /// Installs the admin origin staff magic links land on.
    #[must_use]
    pub fn with_admin_url(mut self, admin_url: impl Into<String>) -> Self {
        self.admin_url = admin_url.into();
        self
    }

    /// Installs the moderation screen the composition root built.
    ///
    /// Passing `None` is meaningful and is the default: every submission holds.
    #[must_use]
    pub fn with_screen(
        mut self,
        screen: Option<std::sync::Arc<dyn ever_now_moderation_api::ModerationScreen>>,
        policy_version: Option<String>,
    ) -> Self {
        self.screen = screen;
        self.policy_version = policy_version;
        self
    }

    /// Installs the checkout rail the composition root built.
    ///
    /// The scope inside it is the SAME object as [`Self::money_scope`] by construction at the
    /// call site: a checkout row stamped with one entity while its ledger entries are stamped
    /// with another would be two answers to "who was merchant of record", in one purchase.
    #[must_use]
    pub fn with_checkout(mut self, checkout: ever_now_checkout::CheckoutDeps) -> Self {
        self.checkout = Some(checkout);
        self
    }

    /// Installs the Gauzy connector's posture the composition root decided.
    ///
    /// Passing `None` is meaningful and is the default: the plugin is off and its routes unmounted.
    #[must_use]
    pub fn with_gauzy(mut self, gauzy: Option<ever_now_plugin_gauzy::Settings>) -> Self {
        self.gauzy = gauzy.map(std::sync::Arc::new);
        self
    }

    /// Shuts the direct money lanes, so every purchase goes through the checkout.
    #[must_use]
    pub fn with_checkout_required(mut self, required: bool) -> Self {
        self.checkout_required = required;
        self
    }
}

/// Refuses to boot a reachable server with the moderation screen faked out.
///
/// `EVER_NOW_MODERATION_ALLOW_ALL=1` replaces the screen with one that passes everything. That is the
/// entire pre-publication defence AUP §8.1 promises, switched off — so it is tied to reachability
/// exactly like the dev-mail door, and for the same reason: an environment name somebody has to
/// remember to unset is not a control.
///
/// It exists because the e2e suite and `tools/run-stack.sh` boot a whole stack on loopback with no
/// `OPENROUTER_API_KEY`, where the honest alternative — every profile save holding — would make the
/// suite assert the fail-closed path and nothing else. A CI runner and a laptop are loopback; a
/// deployment is not.
///
/// # Errors
/// The refusal text, when the door is open on an address other than loopback.
pub fn check_moderation_door_binding(
    allow_all: bool,
    bind: std::net::IpAddr,
) -> Result<(), String> {
    if allow_all && !bind.is_loopback() {
        return Err(format!(
            "EVER_NOW_MODERATION_ALLOW_ALL=1 publishes every submission without screening it, which is \
             the whole of AUP §8.1 — refusing to listen on {bind}. Unset the flag, or bind \
             127.0.0.1 (EVER_NOW_BIND)."
        ));
    }
    Ok(())
}

/// Reads the moderation door. Its only valid explicit value is `1`, like the auth posture: a
/// deployment that typed `EVER_NOW_MODERATION_ALLOW_ALL=0` meaning "off" and a deployment that typed
/// `true` meaning "on" must not both quietly get something.
///
/// # Errors
/// Any explicit value other than `1`.
pub fn moderation_door_from_config(value: Option<&str>) -> Result<bool, String> {
    match value {
        None => Ok(false),
        Some("1") => Ok(true),
        Some(other) => Err(format!(
            "EVER_NOW_MODERATION_ALLOW_ALL is `{other}`; the only value that means anything is `1` \
             (and it may only run on loopback). Unset it to screen submissions normally."
        )),
    }
}

/// The refusal a direct money lane gives when this deployment takes payment at a checkout.
///
/// `402 Payment Required` and not `403`: nothing is wrong with the caller or their credential —
/// the purchase simply has to be paid for, and the body says where. The direct lanes book a
/// `Hold` with no payment behind it; under a real rail the worker would then have to authorise
/// it off-session against a saved instrument, and at launch nobody has one, so the movement
/// would park and the buyer would never hear about it.
///
/// # Why the body leads with a machine-readable token
///
/// This refusal is read by agents, and `payment_required` is the name the agent error vocabulary
/// already uses for it. Leading with the token gives a caller something stable to branch on — the
/// same shape `cap_exceeded`, `console_only` and `seller_kind_mismatch` take on this API — without
/// inventing a JSON error envelope on one route while every other refusal on the surface is a
/// sentence.
///
/// The second half is the part that matters to whoever is reading it at three in the morning: the
/// checkout accepts NO credential, because it is how accounts are born. A caller who arrived here
/// without one is not locked out; they are at the door.
#[must_use]
pub fn checkout_required() -> (StatusCode, String) {
    (
        StatusCode::PAYMENT_REQUIRED,
        "payment_required: this deployment takes payment at the checkout. Prepare one with \
         POST /v1/checkout/intents and complete it. That route accepts no credential, because \
         paying is also how an account is created."
            .to_owned(),
    )
}

/// Resolves the launch authentication posture without permitting an open money deployment.
///
/// D77 requires login for every money/account action. A flag that defaulted off would let one
/// forgotten environment variable reopen caller-supplied buyer and seller identities, so an absent
/// value means on. The variable is accepted for deployment compatibility, but its only valid
/// explicit value is `1`; tests construct the open posture directly as a known-bad control.
///
/// # Errors
/// Any explicit value other than `1`, because silently accepting it would reopen the launch gate.
pub fn require_auth_from_config(value: Option<&str>) -> Result<bool, String> {
    match value {
        None | Some("1") => Ok(true),
        Some(other) => Err(format!(
            "EVER_NOW_REQUIRE_AUTH is `{other}`; D77 requires login for every money/account action. \
             Set EVER_NOW_REQUIRE_AUTH=1 (or omit it, which is now secure by default)."
        )),
    }
}

/// The two facts [`check_gauzy_loopback_binding`] judges, read off a composed state: whether the
/// Gauzy loopback door is open, and whether the checkout rail composed is the in-memory fake —
/// only the fake leaves the direct money lanes open, so "a checkout, not required" is exactly it.
#[must_use]
pub fn gauzy_loopback_posture(state: &AppState) -> (bool, bool) {
    let loopback = state
        .gauzy
        .as_ref()
        .is_some_and(|settings| settings.transport.reach().allows_loopback());
    (
        loopback,
        state.checkout.is_some() && !state.checkout_required,
    )
}

/// Refuses to boot a server with the Gauzy connector's loopback door open on a production posture.
///
/// `EVER_NOW_GAUZY_ALLOW_LOOPBACK=1` lets a seller's Gauzy URL name this machine's loopback, so the
/// connect test call would reach whatever listens there — a sidecar's admin port, a local
/// database. It exists for the fake Gauzy a test or a local stack runs, so it needs BOTH marks of
/// one: the process listens on loopback only (the dev-mail door's rule), and its checkout rail is
/// the in-memory fake — `rail_is_fake` is the rail the composition root built, never
/// `EVER_NOW_DEMO_MODE`, which a compiled provider ignores.
///
/// # Errors
/// The refusal text, when the door is open off loopback or on a rail that is not the fake.
pub fn check_gauzy_loopback_binding(
    loopback: bool,
    rail_is_fake: bool,
    bind: std::net::IpAddr,
) -> Result<(), String> {
    if loopback && !bind.is_loopback() {
        return Err(format!(
            "EVER_NOW_GAUZY_ALLOW_LOOPBACK=1 lets a seller's Gauzy URL reach this machine's loopback, \
             so it may only run on loopback — refusing to listen on {bind}. Unset the flag, or \
             bind 127.0.0.1 (EVER_NOW_BIND)."
        ));
    }
    if loopback && !rail_is_fake {
        return Err(
            "EVER_NOW_GAUZY_ALLOW_LOOPBACK=1 is a development door, and this API's checkout rail is \
             not the in-memory fake (EVER_NOW_RAIL=fake with EVER_NOW_DEMO_MODE=1). Unset the flag."
                .to_owned(),
        );
    }
    Ok(())
}

/// Refuses to boot a reachable server with the dev-mail door open.
///
/// `EVER_NOW_DEV_MAIL=1` turns `/v1/auth/login` into a service that hands the RAW magic-link token back
/// to an anonymous caller, and `/v1/dev/mail?to=` into a reader of any address's mailbox. Together
/// those are account takeover for every account on the instance, by anyone who can reach it. The
/// flag exists because a local magic-link flow has no mailbox, and that is the whole of its
/// legitimate use.
///
/// So the door is tied to reachability rather than to an environment name somebody has to
/// remember to set: with the flag on, the process may only listen on loopback. An operator who
/// wants a public bind gets a refusal at boot — before the first request, not after the first
/// breach — and the two places that legitimately use the door (`tools/run-stack.sh`, the e2e
/// stack) say so by binding loopback explicitly.
///
/// # Errors
/// The refusal text, when the door is open on an address other than loopback.
pub fn check_dev_mail_binding(dev_mail: bool, bind: std::net::IpAddr) -> Result<(), String> {
    if dev_mail && !bind.is_loopback() {
        return Err(format!(
            "EVER_NOW_DEV_MAIL=1 hands the raw magic-link token to anonymous callers and reads any \
             address's mailbox, so it may only run on loopback — refusing to listen on {bind}. \
             Unset the flag, or bind 127.0.0.1 (EVER_NOW_BIND)."
        ));
    }
    Ok(())
}

/// Liveness. Deliberately answers without touching the database: a liveness probe that depends on
/// Postgres turns a slow query into a restart loop, which is how a degradation becomes an outage.
async fn healthz() -> &'static str {
    "ok"
}

/// An explicit fallback keeps the global response policy on unknown paths as well as named routes.
async fn not_found() -> (StatusCode, &'static str) {
    (StatusCode::NOT_FOUND, "not found")
}

/// Apply the origin-wide clickjacking boundary.
///
/// `overriding` is deliberate: handlers do not get to weaken the origin's framing policy. A future
/// embeddable document must live in an explicitly separate router rather than opt itself out here.
pub fn deny_framing<S>(router: Router<S>) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    router
        .layer(SetResponseHeaderLayer::overriding(
            axum::http::header::X_FRAME_OPTIONS,
            axum::http::HeaderValue::from_static("DENY"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            axum::http::header::CONTENT_SECURITY_POLICY,
            axum::http::HeaderValue::from_static("frame-ancestors 'none'"),
        ))
}

/// The build actually running.
///
/// Exists because "the deploy succeeded" and "the new code is serving" are different claims, and
/// only this endpoint can settle the second one.
async fn version(axum::extract::State(state): axum::extract::State<AppState>) -> String {
    state.version.to_owned()
}

/// The rails' notification routes — the authority (D83 §3).
///
/// Stripe has two routes because it signs platform events and connected-account events with
/// DIFFERENT secrets, and one route trying both in turn would turn "wrong secret" into a silent
/// success path. Ever Pay signs every delivery with one endpoint secret, so it has one route.
fn rail_webhooks() -> Router<AppState> {
    Router::new()
        .route("/v1/webhooks/stripe", post(webhooks::platform))
        .route("/v1/webhooks/stripe/connect", post(webhooks::payees))
        .route(
            "/v1/webhooks/stripe/entity/{entity}",
            post(webhooks::platform_for),
        )
        .route(
            "/v1/webhooks/stripe/entity/{entity}/connect",
            post(webhooks::payees_for),
        )
        .route("/v1/webhooks/ever-pay", post(webhooks::ever_pay))
}

/// One booking's routes for its two parties: the relay (D86 §2, one thread per slot) and the live
/// meter (Ever Pay spec 008 US3).
fn my_slot_routes() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/my/slots/{id}/relay",
            get(relay::read).post(relay::post),
        )
        .route("/v1/my/slots/{id}/meter", get(meter::read))
        .route("/v1/my/purchases/{id}/usage", get(purchases::usage))
        .route(
            "/v1/my/purchases/{id}/money-back",
            post(purchases::money_back),
        )
}

/// The seller workspace's webhook endpoints, their version pins and the event replay (spec 034
/// FR-034–FR-036, spec 033 FR-002), merged into [`private_surface`] like the routes below.
fn seller_workspace_webhooks() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/seller-workspace/webhooks",
            get(seller_workspace::list_webhooks).post(seller_workspace::register_webhook),
        )
        .route(
            "/v1/seller-workspace/webhooks/{id}",
            patch(seller_workspace::set_webhook_versions),
        )
        .route(
            "/v1/seller-workspace/webhooks/{id}/disable",
            post(seller_workspace::disable_webhook),
        )
        .route("/v1/seller-workspace/events", get(seller_workspace::events))
}

/// Trial applications (spec 040), merged into [`private_surface`]: every answer names a person and
/// what they want done.
fn trial_routes() -> Router<AppState> {
    Router::new()
        .route("/v1/my/trial-applications", get(trials::mine))
        .route(
            "/v1/sellers/{seller}/trial-applications",
            get(trials::received).post(trials::apply),
        )
        .route(
            "/v1/sellers/{seller}/trial-applications/{id}/decision",
            post(trials::decide_own),
        )
        .route(
            "/v1/sellers/{seller}/trial-applications/{id}/cancel",
            post(trials::cancel_own),
        )
        .route(
            "/v1/seller-workspace/trial-applications",
            get(seller_workspace::trials::list),
        )
        .route(
            "/v1/seller-workspace/trial-applications/{id}/decision",
            post(seller_workspace::trials::decision),
        )
        .route(
            "/v1/seller-workspace/trial-applications/{id}/cancel",
            post(seller_workspace::trials::cancellation),
        )
        .route(
            "/v1/seller-workspace/usage-reports",
            get(seller_workspace::usage::accepted).post(seller_workspace::usage::report),
        )
}

/// The seller workspace's operator windows, payees, payout routing and money read-back (spec 034
/// phases 3 and 4: FR-026–FR-033, FR-041, FR-044, FR-045), merged into [`private_surface`] so they
/// carry its `Cache-Control: private, no-store` and `Vary` exactly as every other workspace route
/// does.
fn seller_workspace_money() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/seller-workspace/accounts/{id}/availability",
            get(seller_workspace::get_availability).put(seller_workspace::put_availability),
        )
        .route(
            "/v1/seller-workspace/payees",
            get(seller_workspace::payees::list).post(seller_workspace::payees::attach),
        )
        .route(
            "/v1/seller-workspace/payees/available",
            get(seller_workspace::payees::available),
        )
        .route(
            "/v1/seller-workspace/payees/onboard",
            post(seller_workspace::payees::onboard),
        )
        .route(
            "/v1/seller-workspace/payees/{id}/detach",
            post(seller_workspace::payees::detach),
        )
        .route(
            "/v1/seller-workspace/accounts/{id}/payee",
            put(seller_workspace::payees::route),
        )
        .route(
            "/v1/seller-workspace/slots",
            get(seller_workspace::readback::slots),
        )
        .route(
            "/v1/seller-workspace/slots/{id}",
            get(seller_workspace::readback::slot),
        )
        .route(
            "/v1/seller-workspace/payouts",
            get(seller_workspace::readback::payouts),
        )
}

/// The Gauzy connector's console routes (spec 041 FR-003), mounted by [`router`] only when the
/// plugin is on. A person's session only — a workspace credential and an API key are refused in
/// `gauzy.rs` — and private like every route of [`private_surface`], with the same two headers.
fn gauzy_surface() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/seller-workspace/gauzy",
            get(gauzy::workspace_read).put(gauzy::workspace_connect),
        )
        .route(
            "/v1/seller-workspace/gauzy/disconnect",
            post(gauzy::workspace_disconnect),
        )
        .route(
            "/v1/seller-workspace/gauzy/mappings",
            put(gauzy::workspace_map),
        )
        .route(
            "/v1/seller-workspace/gauzy/mappings/remove",
            post(gauzy::workspace_unmap),
        )
        .route(
            "/v1/seller-workspace/gauzy/employees",
            get(gauzy::workspace_employees),
        )
        .route(
            "/v1/seller-workspace/gauzy/retry",
            post(gauzy::workspace_retry),
        )
        .route("/v1/my/gauzy", get(gauzy::my_read).put(gauzy::my_connect))
        .route("/v1/my/gauzy/disconnect", post(gauzy::my_disconnect))
        .route("/v1/my/gauzy/mappings", put(gauzy::my_map))
        .route("/v1/my/gauzy/mappings/remove", post(gauzy::my_unmap))
        .route("/v1/my/gauzy/employees", get(gauzy::my_employees))
        .route("/v1/my/gauzy/retry", post(gauzy::my_retry))
        .layer(SetResponseHeaderLayer::overriding(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("private, no-store"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            axum::http::header::VARY,
            axum::http::HeaderValue::from_static("Cookie, Authorization, X-Ever-Now-Session"),
        ))
}

/// Everything under `/v1/my` — the whole private surface (spec 017 FR-004).
///
/// # Why the headers are a layer here and not a line in each handler
///
/// `GET /v1/my/settings` set `private, no-store` and `Vary` in its own handler, and every
/// other private route — the overview, the wallet, the payout standing, the key desk, the
/// relay — would answer with no cache headers at all:
/// `/v1/my/overview` would come back carrying `x-frame-options` and nothing else. A JSON body
/// naming an account's e-mail, its buyers' contact details, its earnings and its API-key
/// prefixes is precisely the payload FR-004 exists for, and "no header" is not "do not
/// store" — it is "decide for yourself", which any shared cache in front of this process is
/// entitled to answer by keeping it.
///
/// So the rule is applied where a route cannot be added without it, exactly as `realtime`
/// below applies its own two headers, rather than in eleven handlers where the twelfth will
/// one day be written without it.
///
/// # Why `Vary` names three headers and not only `Cookie`
///
/// FR-004 writes `Vary: Cookie` because the surface it describes is the browser's. This
/// process is reached by the web app server-side with `x-ever-now-session`, and by an operator's
/// agent with `Authorization: Bearer` (`auth::presented_token`). A `Vary` naming only
/// `Cookie` would name the one credential shape this API does not actually read. All three
/// are listed so the header describes the request keys that genuinely change the body — a
/// superset of what FR-004 asks for, never less.
fn private_surface() -> Router<AppState> {
    Router::new()
        .route("/v1/my/overview", get(my::overview))
        .route("/v1/my/profile", put(profiles::save_profile))
        .route("/v1/my/settings", get(settings::my_settings))
        .route(
            "/v1/my/avatar",
            // The body limit is the policy's cap plus a little slack for framing, applied by the
            // layer rather than by the handler: a limit checked after the body is buffered is not
            // a limit, it is a measurement of what you already accepted.
            put(avatars::put_avatar).layer(axum::extract::DefaultBodyLimit::max(
                avatars::AVATAR_POLICY.max_bytes + 4_096,
            )),
        )
        .route("/v1/my/links/{id}/verify", post(profiles::start_verify))
        .route("/v1/my/wallet", get(wallet::my_wallet))
        // D115: the fee schedule in force, and this account's calendar month against it.
        .route("/v1/fees", get(fees::fees))
        .route("/v1/my/fees", get(fees::my_fees))
        // D96 §2: the operator's credential desk. Every WRITE here refuses an API
        // key — a key must not be able to mint, re-cap or revoke a key, least of all its own. The
        // spend read is the deliberate exception, and it is the route an agent needs most: a key
        // that cannot read its own remaining budget can only discover its cap by hitting it.
        //
        // `/v1/my/keys/spend` is mounted BEFORE `/v1/my/keys/{id}/revoke` for the same reason
        // `/v1/boards/preview` sits above `/v1/boards/{date}`: axum prefers a literal segment to a
        // capture, and a reader should not have to know that to be sure `spend` is not being
        // parsed as a key id.
        .route("/v1/my/keys", get(keys::list).post(keys::issue))
        .route("/v1/my/keys/spend", get(keys::spend))
        .route("/v1/my/keys/{id}/revoke", post(keys::revoke))
        // The operator's OUTBOUND webhook desk (spec 020 US3). Registration and disabling refuse
        // an API key — pointing this product's events at an address is a person's decision — while
        // the list is a read an integration legitimately makes about itself.
        .route(
            "/v1/my/webhooks",
            get(webhook_desk::list).post(webhook_desk::register),
        )
        .route("/v1/my/webhooks/{id}", patch(webhook_desk::set_versions))
        .route("/v1/my/webhooks/{id}/disable", post(webhook_desk::disable))
        .route("/v1/my/payouts", get(payouts::read))
        .route("/v1/my/payouts/onboard", post(payouts::onboard))
        // Spec 034 (D120): the seller workspace. The console half (open a workspace, the owner's
        // second factor) is a person's; `/v1/seller-workspace/*` takes a person OR a workspace
        // credential and scopes every lookup by the caller's workspace.
        .route(
            "/v1/my/workspaces",
            get(seller_workspace::my_workspaces).post(seller_workspace::create_workspace),
        )
        .route(
            "/v1/my/workspaces/{id}/accept",
            post(seller_workspace::accept_invitation),
        )
        .route(
            "/v1/my/second-factor/enrol",
            post(seller_workspace::second_factor_enrol),
        )
        .route(
            "/v1/my/second-factor/confirm",
            post(seller_workspace::second_factor_confirm),
        )
        .route(
            "/v1/my/second-factor/recover",
            post(seller_workspace::second_factor_recover),
        )
        .route("/v1/seller-workspace", get(seller_workspace::overview))
        .route(
            "/v1/seller-workspace/accounts",
            get(seller_workspace::list_accounts).post(seller_workspace::create_account),
        )
        .route(
            "/v1/seller-workspace/accounts/{id}",
            get(seller_workspace::get_account).patch(seller_workspace::patch_account),
        )
        .route(
            "/v1/seller-workspace/accounts/{id}/profile",
            get(seller_workspace::get_profile).put(seller_workspace::put_profile),
        )
        .route(
            "/v1/seller-workspace/accounts/{id}/listing",
            get(seller_workspace::get_listing).put(seller_workspace::put_listing),
        )
        .route(
            "/v1/seller-workspace/credentials",
            get(seller_workspace::list_credentials).post(seller_workspace::mint_credential),
        )
        .route(
            "/v1/seller-workspace/credentials/{id}/revoke",
            post(seller_workspace::revoke_credential),
        )
        .route(
            "/v1/seller-workspace/members",
            get(seller_workspace::list_members).post(seller_workspace::put_member),
        )
        .route(
            "/v1/seller-workspace/members/{id}/remove",
            post(seller_workspace::remove_member),
        )
        .route(
            "/v1/seller-workspace/ownership",
            post(seller_workspace::transfer_ownership),
        )
        .route("/v1/seller-workspace/audit", get(seller_workspace::audit_log))
        .merge(seller_workspace_webhooks())
        .merge(seller_workspace_money())
        .merge(trial_routes())
        .merge(my_slot_routes())
        .layer(SetResponseHeaderLayer::overriding(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("private, no-store"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            axum::http::header::VARY,
            axum::http::HeaderValue::from_static("Cookie, Authorization, X-Ever-Now-Session"),
        ))
}

/// The real-time routes, nested at `/rt` by [`router`].
fn realtime_surface() -> Router<AppState> {
    Router::new()
        .route("/sse", get(sse::stream))
        // A cached or buffered event stream is not a live one. Both headers are applied here, at
        // the only place that can guarantee they cover every real-time route.
        .layer(SetResponseHeaderLayer::overriding(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("no-store"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            axum::http::HeaderName::from_static("x-accel-buffering"),
            axum::http::HeaderValue::from_static("no"),
        ))
}

/// Assembles the HTTP surface.
pub fn router(state: AppState) -> Router {
    let realtime = realtime_surface();

    let site = Router::new()
        .route("/v1/tags/{slug}/board", get(board::tag_board))
        .route("/v1/boards/today", get(boards::today))
        .route("/v1/boards/all", get(boards::all_time))
        // BEFORE the `{date}` route: axum prefers a literal segment over a capture, but stating
        // the order here as well means a reader never has to know that to be sure `preview` is
        // not being parsed as a calendar day.
        .route("/v1/boards/preview", get(boards::preview))
        .route("/v1/boards/{date}", get(boards::for_date))
        // One seller's board-row card, which the front page loads when a row is opened. Two
        // segments after `boards`, so it can never be read as a `{date}`; public and
        // credential-free, and `board::row_card` says why its not-found answer is one answer.
        .route("/v1/boards/cards/{handle}", get(board::row_card))
        .route("/v1/activity", get(activity::feed))
        .route("/v1/tags", get(boards::tags))
        // D100's thirty, as SUGGESTIONS. Not an index of boards — /v1/tags above stays the
        // tags-with-a-claim-today index — and not seeded rows, because a tag is a column on a
        // claim and minting these would mean writing claims nobody made (D61, 016 FR-045).
        .route("/v1/tags/starter", get(boards::starter_tags))
        .route("/v1/days", get(boards::day_list))
        .route("/v1/stats", get(boards::stats))
        // The bounded public lookup. OG022-01 gates the real index; this is the disabled state
        // that gate names, and it keeps no record of what anybody searched for.
        .route("/v1/search", get(search::search))
        // The sitemap's enumeration of indexable handles. `/v1/search` above is a LOOKUP and
        // refuses an empty query by design, so nothing could list the published corpus — which is
        // why `now.ever.co/{handle}` was in no sitemap and a card-only seller had no inbound path at
        // all (016 FR-074, 018 FR-081/FR-082).
        .route("/v1/profiles/published", get(search::published_profiles))
        .route("/v1/auth/login", post(auth::login))
        .route("/v1/auth/verify", post(auth::verify))
        .route("/v1/auth/logout", post(auth::logout))
        // Spec 044: the doors on offer, and the OIDC door's two server-side legs. The
        // browser legs (`/login/ever-id`, `/login/ever-id/callback`) are the web's, because the
        // session cookie is; `sign_in` says how the halves meet.
        .route("/v1/auth/providers", get(sign_in::providers))
        .route("/v1/auth/oidc/{provider}/start", post(sign_in::start))
        .route("/v1/auth/oidc/{provider}/finish", post(sign_in::finish))
        .route("/v1/me", get(auth::me))
        .route("/v1/handles/claim", post(auth::claim))
        // The public "is this name taken" read. It sits beside `claim` rather than
        // under `/v1/profiles/` because a HANDLE is not a profile: a name can be held by an
        // account that has never written a card, and that gap is precisely the state this exists
        // to make visible. The static `claim` segment above wins over this parameter for the exact
        // path `/v1/handles/claim`, so the two do not collide.
        .route("/v1/handles/{handle}", get(auth::handle_state))
        // The rulebook, published. Every moderation verdict is stored as an AUP section
        // number, so the sections have to be readable by the person the verdict was about.
        .route("/v1/policy/prohibited", get(moderation::prohibited_categories))
        // The machine-readable index of this surface. No credential and no database: an index a
        // slow query could take offline is one an integrator cannot rely on when they most need it.
        .route("/v1/openapi.json", get(openapi::openapi))
        // The replay an integrator uses after an outage the ladder outlived. Credentialed, and a
        // key may read it: recovery is exactly the path an agent has to be able to take.
        .route("/v1/events", get(webhook_desk::events))
        .route("/v1/dev/mail", get(auth::dev_mail))
        // Every `/v1/my/*` route lives in `private_surface` above, so the whole private
        // surface carries `private, no-store` and its `Vary` without a handler having to
        // remember. The public avatar read stays HERE, outside it, because
        // `/v1/avatars/{handle}` is a picture anybody may fetch and a shared cache SHOULD keep
        // it.
        .route("/v1/avatars/{handle}", get(avatars::get_avatar))
        // The one money entry that accepts no credential, because it is how accounts are born
        // (payment creates the account). Everything it prepares is booked later, under an account the
        // webhook minted — never under a guest string.
        .route("/v1/checkout/intents", post(checkout::intents))
        .route("/v1/checkout/intents/{id}", get(checkout::read))
        .route("/v1/checkout/intents/{id}/confirm", post(checkout::confirm))
        // The record of a completed purchase, on the checkout's own id and token — see
        // `checkout::receipt`. ToS §7 is published and promises this ("Receipts and invoices name
        // the entity in force at the time of the transaction"); the checkout sheet promises it too
        // ("Your receipt and your sign-in link go here"). This route keeps both promises.
        .route("/v1/checkout/intents/{id}/receipt", get(checkout::receipt))
        .route("/v1/checkout/sessions", post(checkout::hosted))
        .route("/v1/checkout/terms", get(checkout::terms))
        .merge(rail_webhooks())
        .route("/v1/profiles/{handle}", get(profiles::public_profile))
        // A provider's page (spec 046): the sellers a public workspace lists, each as its own
        // profile states it. Public and credential-free, like the profile it links to.
        .route("/v1/providers/{handle}", get(providers::provider))
        // Everyone for hire (spec 050): the market's sellers, whoever owns them, in an order nobody
        // can buy. The boards above are the ranked lists.
        .route("/v1/sellers", get(sellers::sellers))
        // The revealed reviews about one seller (D5). Public, because a track record a buyer
        // cannot read is not a track record.
        .route("/v1/profiles/{handle}/feedback", get(feedback::public))
        // The share kit: the value the seller page's share panel renders and `get_share_kit`
        // returns, so a person and an agent passing a page on are offered the same links.
        .route("/v1/profiles/{handle}/share-kit", get(og::share_kit))
        .route("/out/{id}", get(profiles::out))
        .route("/og/{name}", get(og::profile_card))
        .route("/og/tag/{name}", get(og::tag_card))
        // The MARKET`s own card — what the home page and the prose pages unfurl as. Above
        // `/og/{name}` would be wrong: this is a sibling of the tag route, not a handle, and
        // `market` is not a claimable handle so the two can never collide.
        .route("/og/market.png", get(og::market_card))
        // The moment card, offered only where money settled — the route decides that, not the
        // renderer, and the 404 is tested beside a seller who gets one.
        .route("/og/moment/{name}", get(og::moment_card))
        // The other two moments. Each has its own truth test — top of a tag today, and a rate
        // that strictly rose between two settled sales — so each is its own route rather than a
        // query parameter nobody would read.
        .route("/og/moment/{name}/tag.png", get(og::moment_tag_card))
        .route("/og/moment/{name}/rate.png", get(og::moment_rate_card))
        // The share panel’s QR. A PATH, composed against this deployment’s own origin here, so
        // the route cannot be used as a QR generator pointing anywhere on earth.
        .route("/v1/share/qr", get(og::share_qr))
        .route("/badge/{name}", get(og::seller_badge))
        .route(
            "/v1/tags/{slug}/claims",
            get(claims::today).post(claims::place),
        )
        .route("/v1/sellers/{seller}/market", get(market::market))
        .route("/v1/sellers/{seller}/trial", get(trials::terms))
        .route("/v1/sellers/{seller}/bids", post(market::place_bid))
        .route("/v1/sellers/{seller}/purchases", post(market::place_purchase))
        .route("/v1/sellers/{seller}/listing", put(market::upsert_listing))
        .route("/v1/sellers/{seller}/pause", put(market::set_paused))
        .route(
            "/v1/sellers/{seller}/availability",
            get(market::availability).put(market::put_availability),
        )
        .route("/v1/sellers/{seller}/floor", put(market::reset_floor))
        .route("/v1/slots/{id}", get(slots::slot))
        .route("/v1/slots/{id}/confirm", post(slots::confirm))
        .route("/v1/slots/{id}/dispute", post(slots::dispute))
        // D74 §2.10's free cancellation before a block starts. The ruling is four words long and
        // had no route behind it: a buyer whose plans changed could only sit the block out and
        // then refuse it, which puts a refusal on the seller's record for something the ruling
        // calls free and no-fault.
        .route("/v1/slots/{id}/cancel", post(slots::cancel))
        .route("/v1/slots/{id}/resolve", post(slots::resolve))
        // Two-sided post-slot feedback (D5, D50): one purchased block, one review pair. GET is
        // what the author may see — which, before the reveal, is their own review and the fact
        // that they are waiting.
        .route(
            "/v1/slots/{id}/feedback",
            get(feedback::pair).post(feedback::leave),
        )
        // The MCP read surface (D8.3). One POST, JSON-RPC inside; see crates/api/src/mcp.rs.
        .merge(private_surface())
        .route("/mcp", post(mcp::endpoint))
        .route("/healthz", get(healthz))
        .route("/healthz/version", get(version))
        .nest("/rt", realtime);

    // The staff surface exists only where a second factor can actually be verified (D97 §1).
    //
    // Without `EVER_NOW_TOTP_KEY` the router is never nested, so every `/v1/staff` path falls through
    // to `not_found` — indistinguishable from the routes not existing, which is the point. A
    // deployment that served the queue and the scope desk while silently unable to check a code
    // would be exactly the "unprotected privileged account" D97 exists to prevent, wearing a login
    // page.
    let site = if state.totp_key.is_some() {
        site.nest("/v1/staff", staff::router())
    } else {
        site
    };

    // The Gauzy connector exists only where the deployment switched it on (spec 041, constitution
    // I): off, its paths fall through to `not_found` like any path that was never a route.
    let site = if state.gauzy.is_some() {
        site.merge(gauzy_surface())
    } else {
        site
    }
    .fallback(not_found);

    // RFC 9457 error bodies, applied once over everything rather than at a hundred and fifty
    // return sites — so the hundred and fifty-first refusal cannot forget. It rewrites only a
    // 4xx/5xx whose body is text/plain, which is why the Stripe acknowledgement and the JSON-RPC
    // envelope pass through with the shapes they were chosen for. See `problem.rs`.
    let site = site.layer(axum::middleware::from_fn(problem::problem_json));

    // Conditional requests, OUTSIDE the problem layer so it sees final bodies — an ETag computed
    // before the envelope went on would not match the bytes actually sent. Only 200 GETs with a
    // known length are touched; the SSE stream has no upper size hint and is never read. See
    // `etag.rs`.
    let site = site.layer(axum::middleware::from_fn(etag::conditional));

    deny_framing(site).with_state(state)
}

/// Where GitHub sends a seller back after Connect-to-verify (D58, D84).
///
/// # Why this is a function with a test rather than a `format!` at the call site
///
/// Handles live at the ROOT of `now.ever.co`, so every static top-level path is a name no seller can
/// ever hold. `crates/core/src/handle.rs` states the regime in as many words: *"Every current and
/// planned top-level route... A new static route enters THIS list (and its two copies) before it
/// ships."* **`verify` is in neither reserved list**, so a callback at
/// `{web}/verify/github/callback` would let a seller claim `verify` and shadow the OAuth return.
///
/// Rather than add a twelfth root namespace to D84's wall, the callback lives UNDER `dashboard`,
/// which is already reserved in both copies and is where the seller doing the connecting already
/// is. The test below is what makes that a rule instead of a comment: it asks
/// `is_claimable_handle` about the first segment, so the day anyone moves this path back to a
/// free root name, `cargo test` says so instead of a seller finding out.
#[must_use]
pub fn github_redirect_uri(web_url: &str) -> String {
    format!(
        "{}/dashboard/verify/github/callback",
        web_url.trim_end_matches('/')
    )
}
#[cfg(test)]
mod state_tests {
    use super::{AppState, github_redirect_uri, require_auth_from_config};
    use ever_now_plugin_host::MoneyScope;
    use ever_now_realtime::Hub;

    #[test]
    fn the_validated_boot_scope_is_the_scope_the_api_stores() {
        let scope = MoneyScope::from_parts(Some("ever-co-ltd"), Some("fake-custom"))
            .expect("non-default scope");

        let state = AppState::new(Hub::new()).with_money_scope(scope.clone());

        assert_eq!(state.money_scope.platform_entity, scope.platform_entity);
        assert_eq!(state.money_scope.rail, scope.rail);
        assert_eq!(state.money_scope.fees, scope.fees);
    }

    /// The moderation door is tied to reachability, not to an environment name somebody has to
    /// remember to unset. With it open the server may only listen on loopback, because it switches
    /// off the whole of AUP §8.1.
    /// The Gauzy connector's loopback door is tied to reachability like the dev-mail door: a
    /// seller's URL must never reach the loopback of a pod that serves the world.
    #[test]
    fn the_gauzy_loopback_door_may_only_run_on_loopback() {
        use super::check_gauzy_loopback_binding;
        use std::net::IpAddr;

        let loopback: IpAddr = "127.0.0.1".parse().expect("loopback");
        let public: IpAddr = "0.0.0.0".parse().expect("all interfaces");
        let error = check_gauzy_loopback_binding(true, true, public).expect_err("must refuse");
        assert!(
            error.contains("EVER_NOW_GAUZY_ALLOW_LOOPBACK"),
            "got: {error}"
        );
        // On loopback, but on a live rail (`EVER_NOW_RAIL=stripe` with a stray demo flag).
        let error = check_gauzy_loopback_binding(true, false, loopback).expect_err("must refuse");
        assert!(error.contains("fake"), "got: {error}");
        // The controls: legal on loopback with the fake rail, and the closed door everywhere.
        assert!(check_gauzy_loopback_binding(true, true, loopback).is_ok());
        assert!(check_gauzy_loopback_binding(false, false, public).is_ok());
    }

    #[test]
    fn the_moderation_door_may_only_run_on_loopback() {
        use super::{check_moderation_door_binding, moderation_door_from_config};
        use std::net::IpAddr;

        let loopback: IpAddr = "127.0.0.1".parse().expect("loopback");
        let public: IpAddr = "0.0.0.0".parse().expect("all interfaces");

        let error = check_moderation_door_binding(true, public).expect_err("must refuse");
        assert!(error.contains("AUP §8.1"), "got: {error}");
        assert!(
            error.contains("127.0.0.1"),
            "the refusal says what to do: {error}"
        );

        // Three controls, and all three are needed: the door is legal on loopback, the CLOSED
        // posture is legal everywhere, and a public bind with the door shut is the normal case. A
        // check that refused every combination would satisfy the assertion above and be useless.
        check_moderation_door_binding(true, loopback).expect("loopback is where it is legal");
        check_moderation_door_binding(false, public).expect("a screened deployment binds anywhere");
        check_moderation_door_binding(false, loopback).expect("and on loopback too");

        // Absent means closed; `1` is the only value that opens it; anything else stops the boot
        // rather than being quietly read as on or off.
        assert!(!moderation_door_from_config(None).expect("closed by default"));
        assert!(moderation_door_from_config(Some("1")).expect("explicitly open"));
        for value in ["0", "false", "true", "yes", ""] {
            let error =
                moderation_door_from_config(Some(value)).expect_err("must refuse an ambiguity");
            assert!(error.contains(value), "got: {error}");
        }
    }

    /// A state nobody gave a screen to screens nothing — and that is the fail-closed default rather
    /// than an oversight, so it is asserted rather than assumed.
    #[test]
    fn a_state_with_no_screen_is_the_default() {
        let state = AppState::new(Hub::new());
        assert!(state.screen.is_none());
        assert!(state.policy_version.is_none());

        // The control: installing one is visible on the state, so the `None` above is the default
        // rather than a field that never holds anything.
        let state = state.with_screen(
            Some(std::sync::Arc::new(
                ever_now_moderation_api::fake::FixedScreen::pass(),
            )),
            Some("test".to_owned()),
        );
        assert!(state.screen.is_some());
        assert_eq!(state.policy_version.as_deref(), Some("test"));
    }

    /// D84: the OAuth callback may not sit on a root name a seller could claim.
    ///
    /// The control is the second half — an ordinary seller handle IS claimable. Asserting only that
    /// `dashboard` is reserved would pass just as well against a reserved list that contained every
    /// string. The control uses a name that is genuinely free — not `verify`, which the D84
    /// category-1 expansion reserves as an auth route.
    #[test]
    fn the_github_callback_lives_under_a_reserved_root_name() {
        let uri = github_redirect_uri("https://now.ever.co");
        assert_eq!(uri, "https://now.ever.co/dashboard/verify/github/callback");
        let first = uri
            .strip_prefix("https://now.ever.co/")
            .and_then(|rest| rest.split('/').next())
            .expect("a path");
        assert!(
            !ever_now_core::is_claimable_handle(first),
            "a seller could claim `{first}` and shadow the OAuth return (D84)"
        );
        assert!(
            ever_now_core::is_claimable_handle("maya-chen-4821"),
            "the control: an ordinary seller handle is claimable, so the segment being reserved is \
             a fact about that name, not a list that refuses everything"
        );
        // A trailing slash on EVER_NOW_WEB_URL must not produce a double slash the OAuth app will
        // not match — GitHub compares the redirect URI as a string.
        assert_eq!(
            github_redirect_uri("http://127.0.0.1:8991/"),
            "http://127.0.0.1:8991/dashboard/verify/github/callback"
        );
    }

    #[test]
    fn launch_auth_is_mandatory_and_cannot_be_disabled_by_configuration() {
        assert!(require_auth_from_config(None).expect("secure default"));
        assert!(require_auth_from_config(Some("1")).expect("explicit secure posture"));

        for value in ["0", "false", "yes", ""] {
            let error = require_auth_from_config(Some(value)).expect_err("must refuse open launch");
            assert!(error.contains("EVER_NOW_REQUIRE_AUTH=1"), "got: {error}");
            assert!(error.contains(value), "got: {error}");
        }
    }
}
