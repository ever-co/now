// SPDX-License-Identifier: Apache-2.0
//! The production guard: one function, shared by every command that must never run against a
//! production database (`seed-demo`, `staging mint-credential`, `staging take-over`).
//!
//! It was written for `seed-demo` and lived beside it. The commands that came after must refuse in
//! exactly the same way, and two copies of a guard are two guards that drift, so the conditions and
//! the sentences live here and each command supplies only its own verb and the reason production
//! is not for it.
//!
//! Two independent conditions, and both must hold:
//!
//! 1. **The operator names the database they think they are acting on, and it is the one they
//!    got.** A confirmation that does not match `current_database()` means the connection is not
//!    what the operator believes it is: a stale `DATABASE_URL`, the wrong port-forward, the wrong
//!    terminal. That is the realistic way a development act reaches the wrong environment, and
//!    nothing else in the system catches it.
//! 2. **The name must not look like production.** This one is not overridable, deliberately. A
//!    confirmation flag defends against a slip; it does not defend against being wrong on purpose.
//!
//! Pure functions, so they are testable without a database. The caller reads `current_database()`
//! and calls [`check`] BEFORE its first write: a refusal has to leave the database untouched, or it
//! is only a partial refusal.
//!
//! # What it rests on
//!
//! The database's own name. `ever_now_prod` is refused; a production database named `ever_now`
//! would not be. [`live_key`] is a second, independent sign for a command that reaches the payment
//! rail: a process that holds a live key is not a test environment whatever its database is called.

/// Why a command was refused before it wrote anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub String);

impl core::fmt::Display for Refused {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

/// What a guarded command is, in the two places its refusal names it.
#[derive(Debug, Clone, Copy)]
pub struct Act {
    /// The verb after "refusing to": `seed`, `mint`, `take over`.
    pub verb: &'static str,
    /// Why a production database is not for this command. Printed after the sentence that names
    /// the database, so an operator reads what was refused and then why.
    pub not_on_production: &'static str,
}

/// Whether `name` reads as a production database. `live` counts: it reads as production to every
/// operator who has ever used it.
#[must_use]
pub fn names_production(name: &str) -> bool {
    let lowered = name.to_ascii_lowercase();
    lowered.contains("prod") || lowered.contains("live")
}

/// The guard. `actual` is the connected database's own name (`SELECT current_database()`),
/// `confirmed` is the name the operator typed.
///
/// # Errors
/// [`Refused`] when the two names differ, or when the database's name reads as production — also
/// when the operator confirmed it correctly.
pub fn check(actual: &str, confirmed: &str, act: &Act) -> Result<(), Refused> {
    let verb = act.verb;
    if actual != confirmed {
        return Err(Refused(format!(
            "refusing to {verb}: you confirmed database `{confirmed}`, but this connection is to \
             `{actual}`. Check DATABASE_URL and any port-forward before rerunning."
        )));
    }
    if names_production(actual) {
        return Err(Refused(format!(
            "refusing to {verb}: `{actual}` names a production database. {}",
            act.not_on_production
        )));
    }
    Ok(())
}

/// The prefixes a payment provider gives a key that moves real money: Stripe's secret, restricted
/// and publishable keys, which Ever Pay's keys follow.
const LIVE_PREFIXES: [&str; 3] = ["sk_live_", "rk_live_", "pk_live_"];

/// Refuses a process whose environment holds a live payment key, naming the VARIABLE and never
/// its value. `variables` is the process environment (`std::env::vars()`), passed in so this is
/// testable without one.
///
/// A test environment runs its rail on test keys (D81: nothing takes real money until counsel
/// signs, and then only production does). A command that onboards a payee for somebody else must
/// not do so where the payee would be a real one.
///
/// # Errors
/// [`Refused`], naming the first such variable.
pub fn live_key<I>(variables: I, act: &Act) -> Result<(), Refused>
where
    I: IntoIterator<Item = (String, String)>,
{
    let mut live: Vec<String> = variables
        .into_iter()
        .filter(|(_, value)| {
            let value = value.trim();
            LIVE_PREFIXES.iter().any(|prefix| value.starts_with(prefix))
        })
        .map(|(name, _)| name)
        .collect();
    live.sort();
    match live.first() {
        None => Ok(()),
        Some(name) => Err(Refused(format!(
            "refusing to {}: this process holds a live payment key (`{name}`). {}",
            act.verb, act.not_on_production
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::{Act, check, live_key, names_production};

    const ACT: Act = Act {
        verb: "frobnicate",
        not_on_production: "Frobnication is for test environments.",
    };

    /// The guard refuses both ways, and accepts the case it exists to allow.
    ///
    /// The accepting case is the control. A guard that refuses everything is indistinguishable
    /// from a guard that works until somebody needs it to let a legitimate run through.
    #[test]
    fn it_refuses_a_mismatch_and_refuses_production_and_allows_the_rest() {
        assert!(check("ever_now_dev", "ever_now_dev", &ACT).is_ok());
        assert!(check("ever_now_stage", "ever_now_stage", &ACT).is_ok());

        let mismatch = check("ever_now_prod", "ever_now_dev", &ACT)
            .expect_err("a connection to a database the operator did not name must be refused");
        assert_eq!(
            mismatch.to_string(),
            "refusing to frobnicate: you confirmed database `ever_now_dev`, but this connection is \
             to `ever_now_prod`. Check DATABASE_URL and any port-forward before rerunning."
        );

        // Confirmed AND matching, and still refused: the flag defends against a slip and must not
        // become a way to do it on purpose.
        let production = check("ever_now_prod", "ever_now_prod", &ACT)
            .expect_err("naming production correctly is not permission");
        assert_eq!(
            production.to_string(),
            "refusing to frobnicate: `ever_now_prod` names a production database. Frobnication is \
             for test environments."
        );
        assert!(check("ever_now_live", "ever_now_live", &ACT).is_err());
        assert!(check("EVER_NOW_PROD", "EVER_NOW_PROD", &ACT).is_err());
    }

    #[test]
    fn production_is_read_from_the_name_in_any_case() {
        for name in ["ever_now_prod", "Production", "now-LIVE", "prod_copy"] {
            assert!(names_production(name), "{name}");
        }
        for name in [
            "ever_now_dev",
            "ever_now_stage",
            "ever_now_test",
            "ever_now",
        ] {
            assert!(!names_production(name), "{name}");
        }
    }

    fn environment(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    /// A live key is refused by the variable's name, the value appears nowhere, and test keys —
    /// the control — pass.
    #[test]
    fn a_live_payment_key_is_refused_by_name_and_a_test_key_is_not() {
        let test = environment(&[
            ("STRIPE_SECRET_KEY", "sk_test_abc"),
            ("STRIPE_PUBLISHABLE_KEY", "pk_test_abc"),
            ("EVER_PAY_SECRET_KEY", "rk_test_abc"),
            ("PATH", "/usr/bin"),
        ]);
        assert!(live_key(test, &ACT).is_ok());
        assert!(live_key(environment(&[]), &ACT).is_ok());

        for (name, value) in [
            ("STRIPE_SECRET_KEY", "sk_live_DO_NOT_PRINT"),
            ("EVER_PAY_SECRET_KEY", "rk_live_DO_NOT_PRINT"),
            ("STRIPE_PUBLISHABLE_KEY", " pk_live_DO_NOT_PRINT"),
            ("SOME_OTHER_ENTITY_KEY", "sk_live_DO_NOT_PRINT"),
        ] {
            let refused = live_key(
                environment(&[("STRIPE_WEBHOOK_SECRET", "whsec_x"), (name, value)]),
                &ACT,
            )
            .expect_err("a live key");
            assert_eq!(
                refused.to_string(),
                format!(
                    "refusing to frobnicate: this process holds a live payment key (`{name}`). \
                     Frobnication is for test environments."
                )
            );
            assert!(!refused.to_string().contains("DO_NOT_PRINT"));
        }
    }
}
