// SPDX-License-Identifier: Apache-2.0
//! The Ever Now API server.

use std::net::SocketAddr;

use ever_now_api::{AppState, db_recovery, plugins, router};
use ever_now_realtime::Hub;
use tokio_util::sync::CancellationToken;
use tracing::info;

#[tokio::main]
#[expect(
    clippy::too_many_lines,
    reason = "at the limit before the Ever Now rename; the longer names only made rustfmt wrap lines"
)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,ever_now=debug".into()),
        )
        .init();

    // Plugins start before the listener binds. A process that accepts requests while its plugins
    // are still initialising would serve a half-assembled system, and the first symptom would be
    // an intermittent 404 on a route that "should exist".
    let plugins::Composition {
        mut host,
        screen: built_screen,
        policy_version: built_policy_version,
        assistant: _,
        gauzy,
    } = plugins::build()?;
    host.start().await?;
    info!(surfaces = host.registry().len(), "plugins active");

    // Refuse to boot on a money scope this deployment cannot state.
    //
    // `AppState::new` is infallible and falls back, because tests construct it; a *server* must
    // not. The entity and the rail are hashed into every ledger entry it posts, and a substituted
    // value is not a degraded service — it is a permanent wrong answer written into a chain whose
    // whole purpose is being able to say what happened.
    let scope = ever_now_plugin_host::MoneyScope::from_env()?;
    let require_auth = ever_now_api::require_auth_from_config(
        std::env::var("EVER_NOW_REQUIRE_AUTH").ok().as_deref(),
    )?;
    // Read before the database is looked for, so a mistyped value is a boot failure whether or
    // not the database happens to answer this time.
    let recovery = db_recovery::database_recovery_from_config(
        std::env::var("EVER_NOW_DATABASE_RECOVERY").ok().as_deref(),
    )?;
    // The second-factor key, validated here so a mistyped one is a boot failure rather than a
    // surprise at first enrolment (D97 §1). Absent is legitimate and means the staff surface is
    // simply not served; malformed is a deployment mistake and stops the process.
    let totp_key = ever_now_auth::SeedKey::from_env()?;
    if totp_key.is_none() {
        tracing::warn!("EVER_NOW_TOTP_KEY is not set; /v1/staff is not served by this process");
    }
    info!(
        entity = scope.platform_entity.as_str(),
        rail = scope.rail.as_str(),
        "money scope"
    );

    // The public origin, validated here so a malformed one is a boot failure rather than a wrong
    // address in every magic link this process sends (spec 016 FR-078: `EVER_NOW_WEB_URL` is the sole
    // public-origin input in BOTH runtimes, and startup accepts only an absolute HTTP(S) origin
    // with no credentials, non-root path, query or fragment).
    //
    // `apps/web/serve.mjs` has always refused at boot on the same values; this process accepted
    // them and wrote them into mail. The two now share one rule — `ever_now_core::web_origin` —
    // and one fixture, `tests/fixtures/origin-vectors.json`, that both languages' suites read.
    //
    // The digest is FR-078's "one configuration digest". It is here to be READ: a web pod serving
    // now-dev canonicals beside an API minting now-stage magic links is an entirely plausible
    // misconfiguration, and two boot lines carrying the same sixteen characters is how an operator
    // rules it out in one glance.
    let web_origin = ever_now_core::web_origin::resolve_origin(
        std::env::var("EVER_NOW_WEB_URL").ok().as_deref(),
    )?;
    info!(
        origin = %web_origin,
        digest = %ever_now_core::web_origin::origin_digest(&web_origin),
        "public origin"
    );

    // The sign-in doors (spec 044), parsed by the rule `AppState::new` falls back from: a switch
    // naming a door this deployment cannot open, or half an Ever ID client, stops the process here
    // rather than quietly offering the magic link alone.
    let sign_in = ever_now_api::sign_in::SignIn::from_env(&web_origin)?;
    // The origins a checkout's return address may name (spec 043). A list that does not parse is
    // a deployment mistake and stops the process: honouring none would quietly drop every buyer's
    // way back, and honouring a mistyped one is how a redirect to the wrong site ships.
    let handoff_origins = ever_now_api::handoff::ReturnOrigins::from_env()?;
    // What a trial costs here (spec 040 FR-002). A fee under the minimum sale is refused at boot, as
    // any sale under it is refused.
    let trial_policy =
        ever_now_plugin_trials::TrialPolicy::from_env(ever_now_api::settings::minimum_sale())?;
    let refund_report_wait = ever_now_api::purchases::wait_from_env()?;
    let doors: Vec<&str> = sign_in.offered().iter().map(|door| door.id()).collect();
    info!(
        ?doors,
        ever_id_issuer = sign_in.ever_id().map(|door| door.issuer()),
        "sign-in doors"
    );
    // Discovery once at boot, so an unreachable or misnamed issuer shows in the boot log rather
    // than at the first person's click. A failure is not cached: the first sign-in tries again.
    if let Some(door) = sign_in.ever_id().cloned() {
        tokio::spawn(async move {
            if let Err(error) = door.endpoints().await {
                tracing::warn!(
                    issuer = door.issuer(),
                    %error,
                    "Ever ID discovery failed; the first sign-in will try again"
                );
            }
        });
    }

    // The moderation door, resolved before the state is built so the two cannot disagree about
    // which screen is installed. `EVER_NOW_MODERATION_ALLOW_ALL=1` swaps in a screen that passes
    // everything and is refused on any non-loopback bind, below.
    let moderation_allow_all = ever_now_api::moderation_door_from_config(
        std::env::var("EVER_NOW_MODERATION_ALLOW_ALL")
            .ok()
            .as_deref(),
    )?;
    let (screen, policy_version) =
        choose_screen(moderation_allow_all, built_screen, built_policy_version);
    let (storage, github_connect) = provider_seams()?;

    let mut state = AppState::new(Hub::new())
        .with_money_scope(scope)
        .with_require_auth(require_auth)
        .with_totp_key(totp_key)
        .with_screen(screen, policy_version)
        .with_github_connect(github_connect)
        .with_gauzy(gauzy)
        .with_sign_in(sign_in)
        .with_handoff_origins(handoff_origins)
        .with_trial_policy(trial_policy)
        .with_refund_report_wait(refund_report_wait);
    // D114: the boards' earned sections are cached until earnings move, and every move reaches this
    // process's hub as `earnings.settled` (the relay publishes it, whichever pod marked it). Subscribed
    // before anything can publish, so no settlement can slip between a computation and its cache.
    let pools = state.earned_pools.clone();
    let mut earnings = state.hub.subscribe(ever_now_plugin_host::EARNINGS_TOPIC);
    tokio::spawn(async move {
        // A lag is still news that earnings moved; only a closed hub ends the watch.
        while earnings.recv().await.is_some() {
            pools.invalidate();
        }
    });
    if let Some(store) = storage {
        state = state.with_storage(store);
    }
    // Read from the state rather than the environment a second time: the state settled this once
    // at construction, and a boot check that re-reads the env could disagree with the server it
    // is guarding.
    let dev_mail = state.dev_mail;
    let cancel = CancellationToken::new();
    // Fires when a process that booted without its database sees the database answer again: the
    // listener drains and the process exits, so the next boot composes the database in. Why that
    // is a restart rather than a pool attached in place is in `db_recovery`.
    let restart = CancellationToken::new();
    state = attach_database(state, recovery, &cancel, &restart).await?;
    // Only with the real screen: the development door passes everything, and would publish what an
    // earlier run held.
    if state.pool.is_some() && state.screen.is_some() && !moderation_allow_all {
        tokio::spawn(ever_now_api::recheck::run(state.clone(), cancel.clone()));
    }

    state = attach_checkout(state)?;
    let (gauzy_loopback, rail_is_fake) = ever_now_api::gauzy_loopback_posture(&state);
    let app = router(state);

    let port = port_from_env();
    // Default unchanged (every reachable deployment binds all interfaces); `EVER_NOW_BIND` exists so
    // a local stack can say "loopback" out loud, which is what the dev-mail door requires below.
    let bind: std::net::IpAddr = std::env::var("EVER_NOW_BIND")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(std::net::IpAddr::from([0, 0, 0, 0]));
    // Boot refusal, not a warning: a warning about an open mailbox door is read after the fact.
    ever_now_api::check_dev_mail_binding(dev_mail, bind)?;
    // Same posture for the same reason: a screen that passes everything is AUP §8.1 switched off,
    // and it may only run where nobody but the developer can reach it.
    ever_now_api::check_moderation_door_binding(moderation_allow_all, bind)?;
    // And the Gauzy connector's loopback door: a seller's URL must not reach this pod's loopback.
    ever_now_api::check_gauzy_loopback_binding(gauzy_loopback, rail_is_fake, bind)?;
    let addr = SocketAddr::from((bind, port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    info!(%addr, "listening");

    let shutdown_cancel = cancel.clone();
    let restart_signal = restart.clone();
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                () = restart_signal.cancelled() => {}
            }
            shutdown_cancel.cancel();
            info!("shutting down");
        })
        .await?;

    cancel.cancel();
    host.stop().await;
    if restart.is_cancelled() {
        std::process::exit(db_recovery::EXIT_DATABASE_RECOVERED);
    }
    Ok(())
}

/// The port to listen on: `PORT`, or 8080 when it is unset or not a port number.
fn port_from_env() -> u16 {
    std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(8080)
}

/// Connects, migrates and starts the outbox dispatcher, or — when the database does not answer —
/// leaves the state without one and starts the watch that restarts the process once it does.
///
/// # Errors
/// - A `DATABASE_MAX_CONNECTIONS` that is not a whole number from 1 up: a typo must not quietly
///   fall back to the default pool size. It is read only when `DATABASE_URL` is set.
/// - A migration that fails to apply: serving against a schema that silently lacks a table is the
///   worse outcome.
/// - A fee schedule that cannot be read: a process that does not know its fees must not guess them.
async fn attach_database(
    mut state: AppState,
    recovery: db_recovery::DatabaseRecovery,
    cancel: &CancellationToken,
    restart: &CancellationToken,
) -> Result<AppState, Box<dyn std::error::Error>> {
    // The database is optional: the server still serves health, version and the live stream
    // without one, and a data route answers 503. Refusing to boot would turn a database blip into
    // an outage of everything, including the health endpoint an operator needs.
    if let Ok(url) = std::env::var("DATABASE_URL") {
        let max_connections = ever_now_db::max_connections_from_env(16)?;
        match ever_now_db::connect(&url, max_connections).await {
            Ok(pool) => {
                // One ordered runner for every schema this build owns (D70): the core set, then
                // each plugin's. Boot fails loudly on a bad migration — serving against a schema
                // that silently lacks a table is the worse outcome.
                for set in plugins::migration_sets() {
                    ever_now_db::apply(&pool, &set).await?;
                }
                // D115: the fee schedule in force, read once from its rows. A boot that cannot
                // read its fees stops rather than guessing them.
                let fees = {
                    let mut conn = pool.acquire().await?;
                    ever_now_plugin_host::load_fee_schedule(&mut conn).await?
                };
                state.money_scope = state.money_scope.clone().with_fees(fees);
                // The relay is what makes SSE honest and complete: committed outbox rows and
                // nothing else reach the hub, and every row any process's dispatcher marked
                // reaches this one. It opens its listener in the background, so a pooler that
                // queues the `LISTEN` cannot hold up the bind. Until the listener has heard its
                // first heartbeat this process cannot vouch for its streams: one that opens
                // meanwhile is told it is not live (`sys.stale`) and resynchronised once the relay
                // hears. In practice that is within 5 s, before the readiness probe sends this pod
                // its first visitor.
                let announcements = ever_now_db::PgAnnouncements::disconnected(
                    &pool,
                    ever_now_db::ListenSettings::default(),
                );
                let relay = ever_now_realtime::Relay::new(announcements, state.hub.clone());
                tokio::spawn(relay.run(cancel.clone()));
                let dispatcher = ever_now_realtime::Dispatcher::new(
                    ever_now_db::PgOutboxSource::new(pool.clone()),
                );
                let dispatch_cancel = cancel.clone();
                tokio::spawn(async move {
                    dispatcher
                        .run(std::time::Duration::from_millis(250), dispatch_cancel)
                        .await;
                });
                state = state.with_pool(pool);
            }
            Err(error) => {
                tracing::warn!(%error, "database unreachable; data routes will answer 503");
                watch_for_database(recovery, url, cancel, restart);
            }
        }
    } else {
        tracing::warn!("DATABASE_URL not set; data routes will answer 503");
    }
    Ok(state)
}

/// Starts the watch that turns "the database is back" into a restart, unless it is switched off.
///
/// Without it a process that booted during a database or DNS blip serves `503 no database` on
/// every data route until somebody restarts it by hand, while its `/healthz` keeps it in rotation.
fn watch_for_database(
    recovery: db_recovery::DatabaseRecovery,
    url: String,
    cancel: &CancellationToken,
    restart: &CancellationToken,
) {
    if recovery == db_recovery::DatabaseRecovery::Off {
        tracing::warn!(
            "EVER_NOW_DATABASE_RECOVERY=off: this process stays without a database until it is \
             restarted"
        );
        return;
    }
    let cancel = cancel.clone();
    let restart = restart.clone();
    tokio::spawn(async move {
        if !db_recovery::wait_until_reachable(&url, db_recovery::Backoff::SERVER, &cancel).await {
            return;
        }
        // Siblings that degraded together find the database together; a random wait keeps them
        // from all leaving rotation in the same second.
        let stagger = db_recovery::restart_stagger(db_recovery::RESTART_STAGGER);
        tracing::warn!(
            exit_code = db_recovery::EXIT_DATABASE_RECOVERED,
            stagger_ms = u64::try_from(stagger.as_millis()).unwrap_or(u64::MAX),
            "database reachable again; exiting so this process boots again with it"
        );
        tokio::select! {
            () = cancel.cancelled() => return,
            () = tokio::time::sleep(stagger) => {}
        }
        restart.cancel();
        // The graceful drain in `main` normally finishes first and exits from there. This is the
        // backstop for the connection that never closes on its own, a live-stream subscriber.
        tokio::time::sleep(db_recovery::RECOVERY_DRAIN).await;
        tracing::warn!("connections still open after the drain deadline; exiting anyway");
        std::process::exit(db_recovery::EXIT_DATABASE_RECOVERED);
    });
}

/// Picks the screen this process runs with, and says out loud which one it is.
///
/// The loopback door is the only way a [`ever_now_moderation_api::fake::FixedScreen`] ever reaches a
/// running server, and `check_moderation_door_binding` refuses to bind anywhere but loopback with it
/// on. Both branches log, because the two silent failures here look identical from outside: a
/// deployment publishing everything unscreened, and a deployment holding everything.
fn choose_screen(
    allow_all: bool,
    built: Option<std::sync::Arc<dyn ever_now_moderation_api::ModerationScreen>>,
    policy_version: Option<String>,
) -> (
    Option<std::sync::Arc<dyn ever_now_moderation_api::ModerationScreen>>,
    Option<String>,
) {
    if allow_all {
        tracing::warn!(
            target: "ever_now.moderation",
            "EVER_NOW_MODERATION_ALLOW_ALL=1: NOTHING is screened before publication. This is a \
             loopback-only development door (AUP §8.1 is switched off)."
        );
        return (
            Some(
                std::sync::Arc::new(ever_now_moderation_api::fake::FixedScreen::pass())
                    as std::sync::Arc<dyn ever_now_moderation_api::ModerationScreen>,
            ),
            Some("(allow-all door)".to_owned()),
        );
    }
    if built.is_none() {
        tracing::warn!(
            target: "ever_now.moderation",
            "no moderation screen: every submission will be HELD (D85 fail-closed). Set \
             OPENROUTER_API_KEY to publish."
        );
    }
    (built, policy_version)
}

/// What [`provider_seams`] returns: the object store, and the OAuth app Connect-to-verify runs
/// through. Both are `Option`, because a deployment may configure neither and still serve.
type ProviderSeams = (
    Option<std::sync::Arc<dyn ever_now_storage_api::ObjectStore>>,
    Option<ever_now_plugin_profiles::verify::ConnectConfig>,
);

/// Which implementations are live for the two seams a deployment configures by environment.
///
/// Both are decided HERE and nowhere else (D21 — the composition root is the only crate that
/// knows which implementation is behind a contract), and they are read together because they
/// answer the same question: what can this build actually do for a seller's identity?
///
/// Storage is [`ever_now_api::avatars::object_store_from_env`]'s choice — S3, then the filesystem,
/// then none — and a configured provider that cannot be BUILT is a boot FAILURE, never a fallback:
/// the deployment an operator described is not the one they would be running, and the only person
/// who would notice is a seller.
///
/// D58: verification is EARNED. With no OAuth app there is nothing to earn it through, and the
/// start route says so — there is deliberately no local stub that issues a mark. The callback
/// path is built by [`ever_now_api::github_redirect_uri`] rather than a `format!` here, because it
/// has to sit under a RESERVED root name (D84): handles live at the root of now.ever.co, and
/// `verify` is a name a seller can claim. That function carries the test.
///
/// # Errors
/// When the S3 settings are incomplete or its credentials are unresolvable, or when
/// `EVER_NOW_STORAGE_DIR` names a directory the process cannot use.
fn provider_seams() -> Result<ProviderSeams, Box<dyn std::error::Error>> {
    let storage = ever_now_api::avatars::object_store_from_env()?;
    if storage.is_none() {
        tracing::warn!(
            "neither EVER_NOW_STORAGE_S3_BUCKET nor EVER_NOW_STORAGE_DIR is set; avatar routes will \
             answer 503"
        );
    }
    let github_connect = ever_now_plugin_profiles::verify::ConnectConfig::from_env(
        ever_now_plugin_profiles::verify::Provider::GitHub,
        &ever_now_api::github_redirect_uri(
            &std::env::var("EVER_NOW_WEB_URL")
                .unwrap_or_else(|_| "http://127.0.0.1:8991".to_owned()),
        ),
    );
    info!(
        github_connect = github_connect.is_some(),
        "connect-to-verify"
    );
    Ok((storage, github_connect))
}

/// The checkout rail, built by the SAME function the worker calls with the SAME two variables.
///
/// Both processes must agree about which rail is in force: the rail is stamped on every ledger
/// entry, and the worker will be asked to capture a payment this process prepared.
///
/// A NAMED rail that cannot be built is fatal, for the same reason a malformed money scope is: a
/// deployment configured for Stripe that quietly served a site where nobody can buy anything
/// would be found out by a buyer, not by an operator.
///
/// An UNNAMED rail is not fatal, and deliberately so. This process has always booted without
/// `EVER_NOW_RAIL` — the money scope falls back to the default rail and every data route serves — and
/// both the local stack and the e2e harness start the API that way, naming the rail only on the
/// worker. Refusing here would turn "no checkout surface" into "no site", which is a larger
/// outage than the one it guards against. The checkout routes then answer 503, which is the
/// honest answer to "can I pay?" when nothing was configured to take a payment.
///
/// # Errors
/// When `EVER_NOW_RAIL` names a rail this build cannot compose.
fn attach_checkout(mut state: AppState) -> Result<AppState, Box<dyn std::error::Error>> {
    if state.pool.is_some() {
        // `EVER_NOW_RAIL`, or its alias `EVER_NOW_PAYMENTS_PROVIDER` — the money scope's own reader.
        let configured = ever_now_plugin_host::configured_rail()?;
        let demo_mode = std::env::var("EVER_NOW_DEMO_MODE").is_ok_and(|value| value == "1");
        match ever_now_checkout::compose::build(
            configured.as_deref(),
            demo_mode,
            &state.money_scope,
            &state.web_url,
            state.pool.as_ref(),
        ) {
            Ok(composed) => {
                info!(
                    rail = composed.rail.rail().as_str(),
                    demo = demo_mode,
                    "checkout rail ready"
                );
                // Under a real rail the direct money lanes shut: a browser must not book a hold
                // that the worker would have to authorise off-session against a saved card
                // nobody has yet (D83 §5 is not built). Under the demo fake they
                // stay open, which is what keeps the existing suite passing unchanged.
                //
                // The predicate is the RAIL, not the mode. `!demo_mode` read the wrong fact:
                // `compose::build` ignores demo mode for a compiled provider, so
                // `EVER_NOW_RAIL=stripe EVER_NOW_DEMO_MODE=1` left `/v1/sellers/{s}/bids` and
                // `/v1/tags/{t}/claims` open on a process wired to live Stripe — one stray
                // variable between a checkout-only deployment and a hold with no payment behind it.
                // The checkout's scope carries the rail's FR-041 linkage (D115's counted seller
                // month); the direct lanes settle through the API's own scope, so they share it.
                state.money_scope = composed.deps.scope.clone();
                state = state
                    .with_checkout_required(!composed.fake)
                    .with_checkout(composed.deps);
            }
            Err(error) if configured.is_some() => return Err(error.into()),
            Err(error) => {
                // Not a refusal to start: a deployment with no rail serves everything that
                // needs none, and self-hosting one is allowed. What it cannot do is said here,
                // once, where an operator reads it.
                tracing::warn!(
                    %error,
                    "no payment rail: EVER_NOW_RAIL names none, so the checkout routes answer 503 \
                     and no workspace account can be put on sale until one is configured (a \
                     payee cannot be attached or a payout route read without it)"
                );
            }
        }
    }
    Ok(state)
}
