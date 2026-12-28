// SPDX-License-Identifier: Apache-2.0
//! The Ever Now worker: drains the job queue, and is the only process that moves money at a rail.

use std::sync::Arc;

use ever_now_checkout::compose;
use ever_now_notifier_api::MailDelivery;
use ever_now_plugin_host::MoneyScope;
use ever_now_plugin_mail_resend::{MailConfig, ResendDelivery};
use ever_now_worker::RailContext;
use sqlx::PgPool;
use tracing::{info, warn};

/// Builds the rail this process moves money through.
///
/// # Fake by default, and nothing else without being named
///
/// Only `EVER_NOW_RAIL=fake` together with `EVER_NOW_DEMO_MODE=1` gives the in-memory rail. An omitted
/// rail, fake outside demo mode, or any provider absent from this build refuses to boot.
///
/// That is stricter than "default to the fake and let a real rail be configured", deliberately. A
/// build that silently fell back to the fake when handed `EVER_NOW_RAIL=stripe` would run a deployment
/// that believes it is charging cards and is not — every entry stamped `stripe`, every dashboard
/// green, and no money moving. Refusing to start is the only failure mode an operator cannot miss.
///
/// # What the fake being live actually means, said out loud
///
/// `FakeRail` keeps its state in **process memory**. So a deployment on the fake must run exactly
/// **one** worker — two would each hold half the captures — and a restart forgets every capture,
/// after which a refund against one answers `Permanent "unknown capture"` and parks. It is right
/// for development, tests and the self-host demo, and it is not a payment provider.
///
/// # Why the decision is not made here any more
///
/// The API prepares the payment and this process captures it. If the two disagreed about which
/// rail is in force, the worker would be asked to adopt a payment on a rail it cannot reach. So
/// the decision lives in [`compose::build`], which both composition roots call with the same two
/// variables, and this function is the worker's half of that agreement.
fn build_rail_for(
    configured: Option<&str>,
    demo_mode: bool,
    scope: &MoneyScope,
    web_url: &str,
    pool: Option<&PgPool>,
) -> Result<RailContext, Box<dyn std::error::Error>> {
    let composed = compose::build(configured, demo_mode, scope, web_url, pool)?;
    Ok(RailContext {
        rail: composed.rail,
        outcomes: composed.outcomes,
        // The action layer, carried into the worker so the checkout jobs have a handler and the
        // sweep has a caller. Without it `checkout.void` parks (an outbid buyer stays authorised
        // until the rail expires the hold) and no lost delivery is ever reconciled.
        checkout: Some(composed.deps),
    })
}

/// Builds the mail provider this process delivers `mail_outbox` through — or `None`, said loudly.
///
/// The same posture as [`build_rail_for`], with one deliberate difference: **`none` is a legitimate
/// default here.** A worker with no payment rail cannot exist because money is the product; a
/// worker with no mail provider is every local stack, where `EVER_NOW_DEV_MAIL=1` reads the table
/// instead. So the absence is allowed and warned about once at boot, and what is NOT allowed is
/// `resend` without its key — that deployment believes it is sending login links and is not, and
/// refusing to start is the only way it finds out.
fn build_mail() -> Result<Option<Arc<dyn MailDelivery>>, Box<dyn std::error::Error>> {
    let config = MailConfig::from_env()?;
    build_mail_for(&config, |name| std::env::var(name).ok())
}

/// Pure for the same reason [`build_rail_for`] is: the refusal gets executable coverage and the
/// tests do not race each other on the environment.
fn build_mail_for(
    config: &MailConfig,
    resolve_secret: impl Fn(&str) -> Option<String>,
) -> Result<Option<Arc<dyn MailDelivery>>, Box<dyn std::error::Error>> {
    match config {
        MailConfig::Off => {
            warn!(
                "MAIL IS NOT SENT: EVER_NOW_MAIL_PROVIDER is `none` (the default), so magic links and \
                 notifications are written to mail_outbox and never delivered. Right for a local \
                 stack with EVER_NOW_DEV_MAIL=1; on a reachable deployment nobody can log in. Set \
                 EVER_NOW_MAIL_PROVIDER=resend with RESEND_API_KEY, EVER_NOW_MAIL_FROM and \
                 EVER_NOW_MAIL_IDEMPOTENCY_SCOPE to change this."
            );
            Ok(None)
        }
        MailConfig::Resend(resend) => {
            let provider = ResendDelivery::from_parts(resend, resolve_secret)?;
            info!(
                from = resend.from,
                idempotency_scope = resend.idempotency_scope,
                "mail delivery through resend, drained on its own task beside the money loop"
            );
            Ok(Some(Arc::new(provider) as Arc<dyn MailDelivery>))
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,ever_now=debug".into()),
        )
        .init();

    let url = std::env::var("DATABASE_URL").map_err(
        |_| "DATABASE_URL must be set — a worker with no queue is a process with no job",
    )?;
    let pool = ever_now_db::connect(&url, ever_now_db::max_connections_from_env(8)?).await?;

    // Mail first: it needs nothing but its own configuration, and a deployment that cannot
    // send a login link should find that out before it opens a payment rail.
    let mail = build_mail()?;

    // The money context, read through the SAME function the API uses (D66: the entity is a runtime
    // value, and it is hashed into every entry). Both processes must stamp one value or the chain
    // records two different answers to "who was merchant of record" with no way to tell which was
    // true afterwards.
    let scope = MoneyScope::from_env()?;
    // D115: the fee schedule in force, read once from its rows (the API reads the same ones).
    let scope = {
        let mut conn = pool.acquire().await?;
        scope.with_fees(ever_now_plugin_host::load_fee_schedule(&mut conn).await?)
    };

    // Where notification deep links land (the same variable the API reads); the local default
    // matches run-stack's web port so dev mails link to the dev site.
    //
    // Through the shared rule rather than a lone `trim_end_matches('/')` (spec 016 FR-078: one
    // public-origin input, normalised identically in Rust and Node). The trailing-slash trim this
    // replaces was a third of the rule and the only third anybody had written: a value carrying a
    // path, a query or credentials went straight into every notification deep link this process
    // sends. Fatal rather than a fallback, because a worker that boots with a wrong origin mails
    // the wrong address to a real person — and because the API and `serve.mjs` both refuse the
    // same values, so a deployment that got past those cannot be stopped here by surprise.
    let web_url = ever_now_core::web_origin::resolve_origin(
        std::env::var("EVER_NOW_WEB_URL").ok().as_deref(),
    )?;
    info!(
        origin = %web_url,
        digest = %ever_now_core::web_origin::origin_digest(&web_url),
        "public origin"
    );

    // `EVER_NOW_RAIL`, or its alias `EVER_NOW_PAYMENTS_PROVIDER`: the same reader the money scope uses.
    let configured = ever_now_plugin_host::configured_rail()?;
    let demo_mode = std::env::var("EVER_NOW_DEMO_MODE").is_ok_and(|value| value == "1");
    let rail = build_rail_for(
        configured.as_deref(),
        demo_mode,
        &scope,
        &web_url,
        Some(&pool),
    )?;

    // The pin. `build_rail_for` and `MoneyScope::from_env` read the same variable with the same
    // default, so this cannot fire today — which is the point of asserting it rather than assuming
    // it: the day someone changes one of the two defaults, the worker stops instead of booking
    // every entry under a rail that never saw the money.
    if scope.rail != *rail.rail.rail() {
        return Err(format!(
            "the money scope stamps rail `{}` while this worker is wired to `{}` — every entry it \
             books would name a rail that did not move the money",
            scope.rail,
            rail.rail.rail()
        )
        .into());
    }
    info!(
        rail = rail.rail.rail().as_str(),
        outcome_sources = rail.outcomes.len(),
        "rail ready"
    );
    // Settlements at close and release price the seller fee from the seller's counted month, and
    // the composed checkout's scope carries the rail's FR-041 linkage for exactly that.
    let scope = match &rail.checkout {
        Some(deps) => deps.scope.clone(),
        None => scope,
    };

    // Spec 041: the Gauzy connector, off unless `EVER_NOW_GAUZY=1`. A malformed switch or key stops
    // the boot here rather than at the first write.
    let gauzy = ever_now_plugin_gauzy::Settings::from_env()?;
    // Keyed on the rail this worker was composed with, never on `EVER_NOW_DEMO_MODE`.
    ever_now_worker::gauzy::check_loopback_posture(
        gauzy
            .as_ref()
            .is_some_and(|settings| settings.transport.reach().allows_loopback()),
        rail.rail.rail().as_str(),
    )?;

    let cancel = tokio_util::sync::CancellationToken::new();
    let loop_cancel = cancel.clone();
    let gauzy_task = gauzy.map(|settings| {
        tokio::spawn(ever_now_worker::gauzy::run(
            pool.clone(),
            settings,
            std::time::Duration::from_millis(500),
            cancel.clone(),
        ))
    });
    let handle = tokio::spawn(ever_now_worker::run(
        pool,
        scope,
        rail,
        mail,
        web_url,
        std::time::Duration::from_millis(500),
        loop_cancel,
    ));
    info!("worker running");

    let _ = tokio::signal::ctrl_c().await;
    info!("shutting down");
    cancel.cancel();
    handle.await?;
    if let Some(task) = gauzy_task {
        task.await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::expect_used,
        reason = "an unexpected result is the assertion under test"
    )]

    use ever_now_plugin_host::MoneyScope;
    use ever_now_plugin_mail_resend::MailConfig;

    use super::{build_mail_for, build_rail_for};

    fn scope() -> MoneyScope {
        MoneyScope::from_parts(Some("ever-technologies-ltd"), Some("fake")).expect("valid scope")
    }

    #[test]
    fn no_mail_provider_is_a_legitimate_boot_that_sends_nothing() {
        let provider = build_mail_for(&MailConfig::Off, |_| None).expect("off is allowed");
        assert!(provider.is_none(), "off must not build a provider");
    }

    #[test]
    fn resend_without_its_key_refuses_to_boot_naming_the_variable() {
        let config = MailConfig::from_parts(
            Some("resend"),
            Some("Ever Now <notify@now.ever.co>"),
            Some("test"),
        )
        .expect("valid config");
        let Err(error) = build_mail_for(&config, |_| None) else {
            panic!("resend without its key must not boot");
        };
        let message = error.to_string();
        assert!(message.contains("RESEND_API_KEY"), "got: {message}");
        // Control: the same config with the key resolvable builds the provider.
        let provider = build_mail_for(&config, |name| {
            (name == "RESEND_API_KEY").then(|| "re_test_placeholder".to_owned())
        })
        .expect("key present")
        .expect("a provider");
        assert_eq!(provider.provider(), "resend");
    }

    #[test]
    fn an_explicit_demo_provider_builds_exactly_the_fake_rail() {
        let context = build_rail_for(Some("fake"), true, &scope(), "http://web", None)
            .expect("explicit demo rail");
        assert_eq!(context.rail.rail().as_str(), "fake");
        assert!(
            !context.outcomes.is_empty(),
            "the fake confirmation feed must be wired with the fake rail"
        );
    }

    #[test]
    fn the_fake_rail_never_starts_implicitly_or_outside_demo_mode() {
        for (configured, demo_mode) in [(None, false), (None, true), (Some("fake"), false)] {
            let error = build_rail_for(configured, demo_mode, &scope(), "http://web", None)
                .expect_err("unsafe fake posture");
            let message = error.to_string();
            assert!(message.contains("EVER_NOW_DEMO_MODE=1"), "got: {message}");
            assert!(message.contains("EVER_NOW_RAIL=fake"), "got: {message}");
        }
    }

    /// `unknown` is refused in every build. `stripe` joins it only in a build that did not compile
    /// the provider — see the pair below, which is the control that keeps this test honest.
    #[test]
    fn a_provider_not_compiled_into_this_worker_refuses_to_boot() {
        let error = build_rail_for(Some("unknown"), true, &scope(), "http://web", None)
            .expect_err("provider is absent");
        let message = error.to_string();
        assert!(message.contains("unknown"), "got: {message}");
        assert!(
            message.contains("no such payment provider is compiled"),
            "got: {message}"
        );
    }

    /// Without the feature, `stripe` must refuse exactly as `unknown` does.
    #[cfg(not(feature = "stripe"))]
    #[test]
    fn stripe_refuses_in_a_build_that_did_not_compile_it() {
        let error = build_rail_for(Some("stripe"), true, &scope(), "http://web", None)
            .expect_err("stripe is not in this build");
        assert!(
            error
                .to_string()
                .contains("no such payment provider is compiled"),
            "got: {error}"
        );
    }

    /// With the feature, `stripe` is compiled in — so it gets PAST the "not compiled" refusal and
    /// fails on configuration instead. This is the control for the test above: without it,
    /// "stripe refuses" would be satisfied by a build where stripe refuses for the wrong reason.
    #[cfg(feature = "stripe")]
    #[test]
    fn stripe_is_compiled_in_and_refuses_only_on_configuration() {
        let error = build_rail_for(Some("stripe"), true, &scope(), "http://web", None)
            .expect_err("no secret key is configured in a unit test");
        let message = error.to_string();
        assert!(
            !message.contains("no such payment provider is compiled"),
            "stripe IS compiled into this build; it must not refuse as an unknown provider — got: \
             {message}"
        );
    }
}
