// SPDX-License-Identifier: Apache-2.0
//! The assistant's switch, its spend ceiling and the key it may call with — read once, at
//! composition, and never again.
//!
//! # Dark by default
//!
//! The assistant exists in a process only when [`ENABLED_ENV`] is exactly `1`. Unset, empty, `0`,
//! `true`, `yes` — every other value is off. A switch that guessed at spellings would turn a typo
//! into a live model call, and the cost of the opposite mistake is only that the assistant stays
//! dark until someone writes `1`.
//!
//! # The ceiling is a maximum, not a default
//!
//! D106 caps assistant model spend at USD 50 per UTC day, site-wide. [`SITE_CAP_ENV`] may set a
//! lower figure for one environment; it can never set a higher one, and a higher one stops the boot
//! rather than being clamped, because a clamped value is a configuration that silently means
//! something other than what its author wrote. Unset means the ceiling itself: whether an
//! environment should stand below USD 50 is an open question, so no lower figure is baked in.
//!
//! # The key is the assistant's own
//!
//! The assistant never calls with the moderation screen's key. D104 binding constraint 4 requires
//! the assistant's traffic to be kept apart from D85's screen, and sharing a key would put both on
//! one per-key limit, where a busy chat day could hold every publication. A dedicated key does not
//! by itself separate the upstream pool they share (FR103), but a shared one would guarantee they
//! collide. So: no key of its own, or the same value as the screen's, and the assistant is off.

use core::fmt;

/// The switch. The assistant is on only when this is exactly `1`.
pub const ENABLED_ENV: &str = "EVER_NOW_ASSISTANT_ENABLED";

/// This environment's site-wide daily cap, in USD micros. May lower [`SITE_CEILING_MICROS`], never
/// raise it.
pub const SITE_CAP_ENV: &str = "EVER_NOW_ASSISTANT_SITE_CAP_MICROS";

/// The assistant's own `OpenRouter` key.
pub const API_KEY_ENV: &str = "OPENROUTER_ASSISTANT_API_KEY";

/// D106: USD 50 per UTC day, in micros (`one_currency_unit_equals_1000000_micros`). Only a new
/// ruling raises it. The schema holds the same number on every bucket and limit row.
pub const SITE_CEILING_MICROS: i64 = 50_000_000;

/// Whether the switch is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
    /// The default, and every value that is not exactly `1`.
    Off,
    /// `EVER_NOW_ASSISTANT_ENABLED=1`.
    On,
}

impl Switch {
    /// Reads the switch from its raw value. Only `1` is on.
    #[must_use]
    pub fn parse(raw: Option<&str>) -> Self {
        if raw == Some("1") {
            Self::On
        } else {
            Self::Off
        }
    }
}

/// A configuration that must not boot.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    /// The cap is not a whole number.
    #[error("{SITE_CAP_ENV} must be a whole number of USD micros, got {0:?}")]
    CapNotANumber(String),
    /// The cap is above D106's ceiling.
    #[error(
        "{SITE_CAP_ENV} is {0} micros, above the USD 50 a day ceiling (50000000 micros); only a new \
         ruling raises it"
    )]
    CapAboveCeiling(i64),
    /// The cap is zero or negative.
    #[error(
        "{SITE_CAP_ENV} is {0} micros; a spend cap must be positive — to stop paid calls, switch the \
         assistant off instead"
    )]
    CapNotPositive(i64),
}

/// Everything the assistant reads from its environment, validated.
#[derive(Clone, PartialEq, Eq)]
pub struct AssistantConfig {
    switch: Switch,
    ignored_switch_value: Option<String>,
    site_cap_micros: i64,
}

impl fmt::Debug for AssistantConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AssistantConfig")
            .field("switch", &self.switch)
            .field("site_cap_micros", &self.site_cap_micros)
            .finish_non_exhaustive()
    }
}

impl AssistantConfig {
    /// Reads the configuration through `lookup`, which answers an environment variable's value.
    ///
    /// Taking a lookup rather than reading the process environment is what lets a test state both
    /// postures in one process, with no environment mutation racing another test.
    ///
    /// # Errors
    /// [`ConfigError`] when the site cap is malformed, not positive, or above the ceiling — checked
    /// whether or not the switch is on, because a deployment that would refuse to boot the day it
    /// is switched on is already misconfigured today.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let raw_switch = lookup(ENABLED_ENV);
        let switch = Switch::parse(raw_switch.as_deref());
        let ignored_switch_value = raw_switch
            .filter(|value| switch == Switch::Off && !value.is_empty() && value.as_str() != "0");
        let site_cap_micros = match lookup(SITE_CAP_ENV).filter(|value| !value.trim().is_empty()) {
            None => SITE_CEILING_MICROS,
            Some(raw) => {
                let cap: i64 = raw
                    .trim()
                    .parse()
                    .map_err(|_| ConfigError::CapNotANumber(raw.clone()))?;
                if cap > SITE_CEILING_MICROS {
                    return Err(ConfigError::CapAboveCeiling(cap));
                }
                if cap <= 0 {
                    return Err(ConfigError::CapNotPositive(cap));
                }
                cap
            }
        };
        Ok(Self {
            switch,
            ignored_switch_value,
            site_cap_micros,
        })
    }

    /// Reads the configuration from the process environment.
    ///
    /// # Errors
    /// As [`AssistantConfig::from_lookup`].
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// Whether the switch is on.
    #[must_use]
    pub const fn switch(&self) -> Switch {
        self.switch
    }

    /// A switch value that was present but is not `1` and not an explicit off (`0` or empty) — so
    /// the composition root can say out loud that it read, say, `true` as off.
    #[must_use]
    pub fn ignored_switch_value(&self) -> Option<&str> {
        self.ignored_switch_value.as_deref()
    }

    /// This environment's site-wide daily cap, in USD micros: at most [`SITE_CEILING_MICROS`].
    #[must_use]
    pub const fn site_cap_micros(&self) -> i64 {
        self.site_cap_micros
    }
}

/// What the key situation allows — judged without holding, returning or printing either key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyCheck {
    /// [`API_KEY_ENV`] is unset or blank.
    Missing,
    /// [`API_KEY_ENV`] holds the same value as the moderation screen's key.
    SharesModerationKey,
    /// A key that is the assistant's alone.
    Dedicated,
}

impl KeyCheck {
    /// Compares the assistant's key with the moderation screen's.
    #[must_use]
    pub fn of(assistant_key: Option<&str>, moderation_key: Option<&str>) -> Self {
        let assistant = assistant_key.map(str::trim).filter(|key| !key.is_empty());
        let moderation = moderation_key.map(str::trim).filter(|key| !key.is_empty());
        match (assistant, moderation) {
            (None, _) => Self::Missing,
            (Some(assistant), Some(moderation)) if assistant == moderation => {
                Self::SharesModerationKey
            }
            (Some(_), _) => Self::Dedicated,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AssistantConfig, ConfigError, KeyCheck, SITE_CEILING_MICROS, Switch};

    fn config(pairs: &[(&str, &str)]) -> Result<AssistantConfig, ConfigError> {
        let owned: Vec<(String, String)> = pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        AssistantConfig::from_lookup(move |name| {
            owned
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        })
    }

    #[test]
    fn the_assistant_is_off_unless_the_switch_is_exactly_one() {
        assert_eq!(config(&[]).unwrap().switch(), Switch::Off, "unset");
        for off in ["", "0", "true", "yes", "on", "TRUE", " 1", "1 ", "01"] {
            assert_eq!(
                config(&[("EVER_NOW_ASSISTANT_ENABLED", off)])
                    .unwrap()
                    .switch(),
                Switch::Off,
                "{off:?} must read as off"
            );
        }
        // The control: the one value that is on, so the loop above cannot pass by never being on.
        assert_eq!(
            config(&[("EVER_NOW_ASSISTANT_ENABLED", "1")])
                .unwrap()
                .switch(),
            Switch::On
        );
    }

    #[test]
    fn a_misspelt_switch_is_reported_and_an_explicit_off_is_not() {
        let misspelt = config(&[("EVER_NOW_ASSISTANT_ENABLED", "true")]).unwrap();
        assert_eq!(misspelt.ignored_switch_value(), Some("true"));
        for quiet in ["", "0"] {
            let explicit = config(&[("EVER_NOW_ASSISTANT_ENABLED", quiet)]).unwrap();
            assert_eq!(explicit.ignored_switch_value(), None, "{quiet:?}");
        }
        let on = config(&[("EVER_NOW_ASSISTANT_ENABLED", "1")]).unwrap();
        assert_eq!(on.ignored_switch_value(), None);
    }

    #[test]
    fn an_unset_cap_is_the_ceiling_and_no_lower_figure() {
        assert_eq!(config(&[]).unwrap().site_cap_micros(), SITE_CEILING_MICROS);
        assert_eq!(SITE_CEILING_MICROS, 50_000_000, "D106: USD 50 in micros");
        assert_eq!(
            config(&[("EVER_NOW_ASSISTANT_SITE_CAP_MICROS", "  ")])
                .unwrap()
                .site_cap_micros(),
            SITE_CEILING_MICROS
        );
    }

    #[test]
    fn an_environment_may_lower_the_cap_and_never_raise_it() {
        assert_eq!(
            config(&[("EVER_NOW_ASSISTANT_SITE_CAP_MICROS", "5000000")])
                .unwrap()
                .site_cap_micros(),
            5_000_000
        );
        assert_eq!(
            config(&[("EVER_NOW_ASSISTANT_SITE_CAP_MICROS", "50000000")])
                .unwrap()
                .site_cap_micros(),
            SITE_CEILING_MICROS,
            "the ceiling itself is allowed"
        );
        assert_eq!(
            config(&[("EVER_NOW_ASSISTANT_SITE_CAP_MICROS", "50000001")]),
            Err(ConfigError::CapAboveCeiling(50_000_001)),
            "one micro above the ceiling stops the boot"
        );
        assert_eq!(
            config(&[("EVER_NOW_ASSISTANT_SITE_CAP_MICROS", "0")]),
            Err(ConfigError::CapNotPositive(0))
        );
        assert_eq!(
            config(&[("EVER_NOW_ASSISTANT_SITE_CAP_MICROS", "-1")]),
            Err(ConfigError::CapNotPositive(-1))
        );
        assert!(matches!(
            config(&[("EVER_NOW_ASSISTANT_SITE_CAP_MICROS", "50.0")]),
            Err(ConfigError::CapNotANumber(_))
        ));
        // Checked with the switch off too: the day it is switched on is too late to find out.
        assert_eq!(
            config(&[
                ("EVER_NOW_ASSISTANT_ENABLED", "0"),
                ("EVER_NOW_ASSISTANT_SITE_CAP_MICROS", "90000000")
            ]),
            Err(ConfigError::CapAboveCeiling(90_000_000))
        );
    }

    #[test]
    fn the_debug_output_names_no_switch_value_it_did_not_need() {
        let rendered = format!(
            "{:?}",
            config(&[("EVER_NOW_ASSISTANT_ENABLED", "true")]).unwrap()
        );
        assert!(rendered.contains("site_cap_micros"), "{rendered}");
        assert!(!rendered.contains("true"), "{rendered}");
    }

    #[test]
    fn the_assistant_never_borrows_the_moderation_key() {
        assert_eq!(KeyCheck::of(None, Some("sk-mod")), KeyCheck::Missing);
        assert_eq!(KeyCheck::of(Some("   "), Some("sk-mod")), KeyCheck::Missing);
        assert_eq!(
            KeyCheck::of(Some("sk-mod"), Some("sk-mod")),
            KeyCheck::SharesModerationKey
        );
        assert_eq!(
            KeyCheck::of(Some(" sk-mod "), Some("sk-mod")),
            KeyCheck::SharesModerationKey,
            "whitespace does not make a shared key a different one"
        );
        // The controls: a key of its own is accepted, with or without a moderation key beside it.
        assert_eq!(
            KeyCheck::of(Some("sk-assistant"), Some("sk-mod")),
            KeyCheck::Dedicated
        );
        assert_eq!(
            KeyCheck::of(Some("sk-assistant"), None),
            KeyCheck::Dedicated
        );
    }
}
