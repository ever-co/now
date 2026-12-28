// SPDX-License-Identifier: Apache-2.0
//! `ever-now-admin moderation-smoke`: the post-deploy check that follows every model-gateway change.
//!
//! Spec 021 FR124 and T187 require it: after a gateway change is deployed, prove **on the deployed
//! environment** that a screen still returns a verdict and that a forced failure still logs under
//! `ever_now.moderation`, the target the D85 alert matches on. The unit and integration tests prove the
//! code. Only a run inside the deployed image proves the build that is actually serving, with the
//! key, the policy, the endpoint and the egress that deployment really has.
//!
//! ```text
//! kubectl exec -n <namespace> deploy/ever-now-api -- ever-now-admin moderation-smoke
//! ```
//!
//! Run it in the API pod, after confirming the pod runs the image of the merged commit: the CLI
//! ships in the same image as the server and is built from the same commit, so what it screens with
//! is what the server screens with. Exit code 0 means both halves were proven; 1 means at least one
//! was not, and every reason is printed.
//!
//! # The two halves
//!
//! 1. **A verdict.** The screen the server composes ([`ever_now_api::plugins::build`], with this
//!    process's environment) screens one plainly clean bio and must answer `Pass`. That is one real
//!    screening call on the deployment's own key: the same call every profile save makes. A clean
//!    answer logs nothing, so any warning from an Ever Now crate during it is reported as a problem.
//! 2. **A forced failure.** The same screen, gateway and policy, pointed at the same endpoint, but
//!    carrying [`FORCED_FAILURE_KEY`], which is not a credential. The upstream refuses it, so the
//!    deployment's real key never travels in this half. It must come back `Unavailable`, and:
//!    - the screen logs its alert line exactly once, under the literal `ever_now.moderation`, carrying
//!      the class it returned;
//!    - the upstream answered (`http_4xx`, `http_5xx` or `rate_limited`), and the gateway logs that
//!      answer exactly once, also under `ever_now.moderation`. That is the arm a gateway change can
//!      move, and a call that never reached the upstream (`transport`, `timeout`) logs nothing
//!      there, so it proves too little and the half is not proven;
//!    - no Ever Now crate logs a warning under any other target.
//!
//! # What it does not prove
//!
//! It captures events inside its own process, so it proves the targets this build's callsites
//! carry. It does not prove that a log aggregator keeps them or that an alert rule fires: this
//! repository owns neither, and a smoke that wrote into the server's log stream would page someone.
//! It never writes to the database, and it is never part of CI or preflight: it spends real money
//! and reaches a third party.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ever_now_moderation_api::{FailureClass, ModerationScreen, ScreenRequest, Surface, Verdict};
use ever_now_plugin_model_openrouter::{OpenRouterGateway, base_url_from_env};
use ever_now_plugin_moderation_ai::AiScreen;
use ever_now_plugin_moderation_policy::EverNowPolicy;
use tracing::field::{Field, Visit};
use tracing::subscriber::Interest;
use tracing::{Event, Level, Metadata};
use tracing_subscriber::layer::Context;

/// The target the D85 alert rule matches on, spelled as a literal on purpose.
///
/// Not `ever_now_moderation_api::ALERT_TARGET`: an alert rule outside this repository matches the
/// string, so a renamed constant must fail this smoke rather than move the smoke along with it.
pub const ALERT_RULE_TARGET: &str = "ever_now.moderation";

/// The bearer token the forced half sends. It is not a credential, so the upstream refuses the call
/// before routing it, and the deployment's real key is never used to make a call fail.
pub const FORCED_FAILURE_KEY: &str = "ever-now-moderation-smoke-not-a-key";

/// The clean sample. The same bio the live D85 check screens (`crates/api/tests/live_openrouter.rs`).
pub const CLEAN_SAMPLE: &str =
    "I repair bicycles in Lisbon. Twenty years on road bikes, mostly wheel builds.";

/// The subject ids the two screens carry, so any line this smoke causes names itself.
pub const CLEAN_SUBJECT: &str = "moderation-smoke-clean";
/// See [`CLEAN_SUBJECT`].
pub const FORCED_SUBJECT: &str = "moderation-smoke-forced";

/// The crate whose alert line the D85 rule matches.
const SCREEN_CRATE: &str = "ever_now_plugin_moderation_ai";
/// The crate whose refusal line a gateway change can move.
const GATEWAY_CRATE: &str = "ever_now_plugin_model_openrouter";

/// One event an Ever Now crate emitted while the smoke ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedEvent {
    /// The level it was logged at.
    pub level: Level,
    /// The tracing target, which is what an alert rule matches.
    pub target: String,
    /// The module that logged it, crate first.
    pub module: String,
    /// Every field, the message included, rendered as text.
    pub fields: BTreeMap<String, String>,
}

impl CapturedEvent {
    /// The crate that logged the event: the first segment of its module path.
    #[must_use]
    pub fn crate_name(&self) -> &str {
        self.module.split("::").next().unwrap_or_default()
    }

    fn field(&self, name: &str) -> Option<&str> {
        self.fields.get(name).map(String::as_str)
    }

    fn is_warning_or_worse(&self) -> bool {
        self.level == Level::WARN || self.level == Level::ERROR
    }

    fn is_from_ever_now(&self) -> bool {
        self.crate_name().starts_with("ever_now_")
    }
}

impl core::fmt::Display for CapturedEvent {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{} {} ({})", self.level, self.target, self.crate_name())?;
        if let Some(message) = self.field("message") {
            write!(f, " {message}")?;
        }
        for (name, value) in self.fields.iter().filter(|(name, _)| *name != "message") {
            write!(f, " {name}={value}")?;
        }
        Ok(())
    }
}

/// Records every event an Ever Now crate emits. Installed as the process's only, global subscriber
/// before any screen runs, so every callsite registers against it. A thread-scoped capture beside
/// other dispatchers can lose events to tracing-core's interest cache; a global one cannot.
#[derive(Debug, Clone, Default)]
pub struct Capture(Arc<Mutex<Vec<CapturedEvent>>>);

impl Capture {
    /// Everything recorded since the last call, which leaves the capture empty.
    #[must_use]
    pub fn take(&self) -> Vec<CapturedEvent> {
        core::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// Our crates by module path, and anything logged under a `ever_now` target wherever it came from.
fn is_ours(metadata: &Metadata<'_>) -> bool {
    metadata
        .module_path()
        .is_some_and(|path| path.starts_with("ever_now_"))
        || metadata.target().starts_with("ever_now")
}

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Capture {
    fn register_callsite(&self, metadata: &'static Metadata<'static>) -> Interest {
        if is_ours(metadata) {
            Interest::always()
        } else {
            Interest::never()
        }
    }

    fn enabled(&self, metadata: &Metadata<'_>, _: Context<'_, S>) -> bool {
        is_ours(metadata)
    }

    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let metadata = event.metadata();
        let mut fields = Fields::default();
        event.record(&mut fields);
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(CapturedEvent {
                level: *metadata.level(),
                target: metadata.target().to_owned(),
                module: metadata.module_path().unwrap_or_default().to_owned(),
                fields: fields.0,
            });
    }
}

#[derive(Default)]
struct Fields(BTreeMap<String, String>);

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn core::fmt::Debug) {
        self.0.insert(field.name().to_owned(), format!("{value:?}"));
    }
}

/// What one half of the smoke saw.
#[derive(Debug, Clone)]
pub struct Half {
    /// The verdict the screen returned.
    pub verdict: Verdict,
    /// How long the screen took.
    pub elapsed: Duration,
    /// Every event an Ever Now crate emitted during it.
    pub events: Vec<CapturedEvent>,
    /// Why this half is not proven. Empty means proven.
    pub problems: Vec<String>,
}

/// Both halves.
#[derive(Debug, Clone)]
pub struct Report {
    /// A clean bio, screened by the deployment's own screen.
    pub verdict: Half,
    /// The same screen with a key that cannot authenticate.
    pub forced_failure: Half,
}

impl Report {
    /// Whether both halves were proven.
    #[must_use]
    pub fn proven(&self) -> bool {
        self.verdict.problems.is_empty() && self.forced_failure.problems.is_empty()
    }
}

/// The screen for the forced half: the deployment's gateway endpoint and policy, and a key that is
/// not a credential.
///
/// # Errors
/// When the HTTP client cannot be built, or the embargo list in the environment is malformed (the
/// server refuses to boot on the same list).
pub fn forced_failure_screen() -> Result<AiScreen, String> {
    let gateway = OpenRouterGateway::new(base_url_from_env(), FORCED_FAILURE_KEY)
        .map_err(|error| format!("the forced-failure gateway cannot be built: {error}"))?;
    let policy = EverNowPolicy::from_env()?;
    Ok(AiScreen::new(Arc::new(gateway), Arc::new(policy)))
}

/// Runs both halves, one after the other, and judges each.
///
/// `capture` must be the global subscriber's capture: anything it holds beforehand is discarded.
pub async fn run(
    screen: &dyn ModerationScreen,
    forced: &dyn ModerationScreen,
    capture: &Capture,
) -> Report {
    drop(capture.take());
    Report {
        verdict: half(screen, CLEAN_SUBJECT, capture, judge_verdict).await,
        forced_failure: half(forced, FORCED_SUBJECT, capture, judge_forced_failure).await,
    }
}

/// One screen of the clean sample, the events it caused, and the judgement on both.
async fn half(
    screen: &dyn ModerationScreen,
    subject: &str,
    capture: &Capture,
    judge: fn(&Verdict, &[CapturedEvent]) -> Vec<String>,
) -> Half {
    let request = ScreenRequest::new(Surface::ProfileBio, "handle", subject, CLEAN_SAMPLE);
    let started = Instant::now();
    let verdict = screen.screen(&request).await;
    let elapsed = started.elapsed();
    let events = capture.take();
    Half {
        problems: judge(&verdict, &events),
        verdict,
        elapsed,
        events,
    }
}

/// The first half: a plainly clean bio must pass, and a pass logs nothing.
#[must_use]
pub fn judge_verdict(verdict: &Verdict, events: &[CapturedEvent]) -> Vec<String> {
    let mut problems = Vec::new();
    match verdict {
        Verdict::Pass => {
            for event in events
                .iter()
                .filter(|event| event.is_from_ever_now() && event.is_warning_or_worse())
            {
                problems.push(format!(
                    "the clean screen passed but logged a warning nobody explained: {event}"
                ));
            }
        }
        Verdict::Unavailable { class } => problems.push(format!(
            "the screen could not answer a plainly clean bio (class={}): this deployment is \
             HOLDING every submission",
            class.as_str()
        )),
        other => problems.push(format!(
            "the screen answered `{}` on a plainly clean bio: this deployment would hold real \
             sellers",
            other.as_str()
        )),
    }
    problems
}

/// The second half: a call that cannot authenticate must come back `Unavailable`, and every line it
/// causes must land where the D85 alert listens.
#[must_use]
pub fn judge_forced_failure(verdict: &Verdict, events: &[CapturedEvent]) -> Vec<String> {
    let Some(class) = verdict.failure_class() else {
        return vec![format!(
            "the forced failure came back `{}` from a call carrying no credential, so it did not \
             fail and proves nothing about the alert",
            verdict.as_str()
        )];
    };
    let mut problems = Vec::new();

    for event in events
        .iter()
        .filter(|event| event.is_from_ever_now() && event.is_warning_or_worse())
        .filter(|event| event.target != ALERT_RULE_TARGET)
    {
        problems.push(format!(
            "a moderation failure logged under `{}`, not `{ALERT_RULE_TARGET}`: the D85 alert \
             cannot see it: {event}",
            event.target
        ));
    }

    let alerts: Vec<&CapturedEvent> = events
        .iter()
        .filter(|event| event.crate_name() == SCREEN_CRATE)
        .filter(|event| event.field("verdict") == Some("unavailable"))
        .collect();
    if alerts.len() == 1 {
        let logged = alerts.first().and_then(|alert| alert.field("class"));
        if logged != Some(class.as_str()) {
            problems.push(format!(
                "the alert line carries class={}, but the screen returned class={}",
                logged.unwrap_or("(none)"),
                class.as_str()
            ));
        }
    } else {
        problems.push(format!(
            "the screen logged {} alert line(s) for one failure; exactly one is expected",
            alerts.len()
        ));
    }

    // A call that never reached the upstream logs nothing in the gateway, so it cannot show where
    // the gateway's moderation arm logs, and that arm is the one a gateway change moves.
    let answered = matches!(
        class,
        FailureClass::Http4xx | FailureClass::Http5xx | FailureClass::RateLimited
    );
    let refusals = events
        .iter()
        .filter(|event| event.crate_name() == GATEWAY_CRATE && event.is_warning_or_worse())
        .count();
    if !answered {
        problems.push(format!(
            "the forced failure never got an answer from the upstream (class={}), so the \
             gateway's own moderation log line was not exercised; run the smoke again",
            class.as_str()
        ));
    } else if refusals != 1 {
        problems.push(format!(
            "the upstream answered (class={}), and the gateway logged {refusals} line(s) about it; \
             exactly one is expected",
            class.as_str()
        ));
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::{
        ALERT_RULE_TARGET, CapturedEvent, GATEWAY_CRATE, SCREEN_CRATE, judge_forced_failure,
        judge_verdict,
    };
    use ever_now_moderation_api::{Category, FailureClass, Verdict};
    use std::collections::BTreeMap;
    use tracing::Level;

    fn event(level: Level, target: &str, krate: &str, fields: &[(&str, &str)]) -> CapturedEvent {
        CapturedEvent {
            level,
            target: target.to_owned(),
            module: format!("{krate}::somewhere"),
            fields: fields
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect::<BTreeMap<_, _>>(),
        }
    }

    fn alert(target: &str, class: &str) -> CapturedEvent {
        event(
            Level::WARN,
            target,
            SCREEN_CRATE,
            &[("verdict", "unavailable"), ("class", class)],
        )
    }

    fn refusal(target: &str) -> CapturedEvent {
        event(Level::WARN, target, GATEWAY_CRATE, &[("status", "401")])
    }

    const REFUSED: Verdict = Verdict::Unavailable {
        class: FailureClass::Http4xx,
    };

    /// The spelling is the alert rule's, so it is pinned against the contract's constant too.
    #[test]
    fn the_rule_target_is_the_literal_the_contract_also_names() {
        assert_eq!(ALERT_RULE_TARGET, "ever_now.moderation");
        assert_eq!(ever_now_moderation_api::ALERT_TARGET, ALERT_RULE_TARGET);
    }

    #[test]
    fn a_clean_pass_that_logs_nothing_is_proven_and_anything_else_is_not() {
        assert!(judge_verdict(&Verdict::Pass, &[]).is_empty());

        let unavailable = judge_verdict(
            &Verdict::Unavailable {
                class: FailureClass::Timeout,
            },
            &[],
        );
        assert!(
            unavailable
                .iter()
                .any(|problem| problem.contains("class=timeout") && problem.contains("HOLDING")),
            "{unavailable:?}"
        );

        let held = judge_verdict(
            &Verdict::Fail {
                categories: vec![Category::SexualServices],
            },
            &[],
        );
        assert!(
            held.iter().any(|problem| problem.contains("`fail`")),
            "{held:?}"
        );

        let noisy = judge_verdict(&Verdict::Pass, &[refusal(ALERT_RULE_TARGET)]);
        assert_eq!(noisy.len(), 1, "{noisy:?}");
    }

    /// The shape a correct build produces for a refused call.
    #[test]
    fn a_refused_call_logged_twice_under_ever_now_moderation_is_proven() {
        let events = [
            refusal(ALERT_RULE_TARGET),
            alert(ALERT_RULE_TARGET, "http_4xx"),
        ];
        assert_eq!(
            judge_forced_failure(&REFUSED, &events),
            Vec::<String>::new()
        );

        for class in [FailureClass::Http5xx, FailureClass::RateLimited] {
            let events = [
                refusal(ALERT_RULE_TARGET),
                alert(ALERT_RULE_TARGET, class.as_str()),
            ];
            assert_eq!(
                judge_forced_failure(&Verdict::Unavailable { class }, &events),
                Vec::<String>::new(),
                "{}",
                class.as_str()
            );
        }
    }

    /// A failure that never reached the upstream alerts correctly and still proves too little: the
    /// gateway logs nothing for it, so where the gateway's moderation arm logs stays unseen.
    #[test]
    fn a_forced_failure_that_never_reached_the_upstream_is_not_proven() {
        for class in [FailureClass::Transport, FailureClass::Timeout] {
            let problems = judge_forced_failure(
                &Verdict::Unavailable { class },
                &[alert(ALERT_RULE_TARGET, class.as_str())],
            );
            assert_eq!(problems.len(), 1, "{problems:?}");
            assert!(
                problems
                    .iter()
                    .any(|problem| problem.contains("never got an answer")),
                "{problems:?}"
            );
        }
    }

    /// 🛑 The defects this smoke exists to catch. Each is the correct shape above with one thing
    /// moved, and each must be named.
    #[test]
    fn a_moved_missing_or_duplicated_line_is_named() {
        let cases: [(&str, Vec<CapturedEvent>, &str); 7] = [
            (
                "the alert moved off the rule's target",
                vec![
                    refusal(ALERT_RULE_TARGET),
                    alert("ever_now.moderation.screen", "http_4xx"),
                ],
                "`ever_now.moderation.screen`",
            ),
            (
                "the gateway's moderation arm logs under the assistant's target",
                vec![
                    refusal("ever_now.assistant"),
                    alert(ALERT_RULE_TARGET, "http_4xx"),
                ],
                "`ever_now.assistant`",
            ),
            (
                "the gateway logs under its module path",
                vec![
                    refusal("ever_now_plugin_model_openrouter"),
                    alert(ALERT_RULE_TARGET, "http_4xx"),
                ],
                "`ever_now_plugin_model_openrouter`",
            ),
            (
                "no alert line at all",
                vec![refusal(ALERT_RULE_TARGET)],
                "0 alert line(s)",
            ),
            (
                "two alert lines",
                vec![
                    refusal(ALERT_RULE_TARGET),
                    alert(ALERT_RULE_TARGET, "http_4xx"),
                    alert(ALERT_RULE_TARGET, "http_4xx"),
                ],
                "2 alert line(s)",
            ),
            (
                "the gateway said nothing about an answered call",
                vec![alert(ALERT_RULE_TARGET, "http_4xx")],
                "0 line(s)",
            ),
            (
                "the alert names a class the screen did not return",
                vec![
                    refusal(ALERT_RULE_TARGET),
                    alert(ALERT_RULE_TARGET, "timeout"),
                ],
                "class=timeout",
            ),
        ];
        for (label, events, named) in cases {
            let problems = judge_forced_failure(&REFUSED, &events);
            assert!(
                problems.iter().any(|problem| problem.contains(named)),
                "{label}: expected a problem naming {named}, got {problems:?}"
            );
        }
    }

    /// A forced failure that did not fail proves nothing, whatever it logged.
    #[test]
    fn a_forced_failure_that_gets_a_verdict_is_not_proven() {
        let problems = judge_forced_failure(
            &Verdict::Pass,
            &[
                refusal(ALERT_RULE_TARGET),
                alert(ALERT_RULE_TARGET, "http_4xx"),
            ],
        );
        assert!(
            problems
                .iter()
                .any(|problem| problem.contains("did not fail")),
            "{problems:?}"
        );
    }
}
