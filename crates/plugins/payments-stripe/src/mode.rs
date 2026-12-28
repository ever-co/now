// SPDX-License-Identifier: Apache-2.0
//! Test mode until counsel signs (D81) — the gate that keeps a live key from booting by accident.
//!
//! A deployment stays in Stripe TEST mode until the legal set's banner comes off. That must be a
//! property of the *process*, not of whichever secret happened to be pasted into a manifest, so:
//!
//! - every entity's secret is classified by prefix (`sk_test_` / `rk_test_` → test, `sk_live_` /
//!   `rk_live_` → live; anything else refuses the boot naming the VARIABLE, never the value);
//! - a live key boots **only** if the entity's config says `live_allowed: true` **and** the
//!   operator typed [`LIVE_ACK`] into `EVER_NOW_STRIPE_LIVE_MODE_ACK` — a literal a person must type,
//!   not a boolean a template can default;
//! - the publishable key must sit on the same side of the line as the secret, or the browser
//!   would be initialised for one mode while the server prepared payments in the other.

use ever_now_payments_api::RailMode;
use ever_now_plugin_api::{PluginError, PluginResult};

use crate::MANIFEST;

/// The variable an operator acknowledges live mode in.
pub const LIVE_ACK_ENV: &str = "EVER_NOW_STRIPE_LIVE_MODE_ACK";
/// The one value that acknowledges it.
pub const LIVE_ACK: &str = "D81-counsel-signed";

/// Which mode a secret key belongs to, from its prefix alone.
///
/// # Errors
/// A message naming `variable` — never the value — when the shape is neither.
pub fn classify_secret(variable: &str, secret: &str) -> PluginResult<RailMode> {
    if secret.starts_with("sk_test_") || secret.starts_with("rk_test_") {
        Ok(RailMode::Test)
    } else if secret.starts_with("sk_live_") || secret.starts_with("rk_live_") {
        Ok(RailMode::Live)
    } else {
        Err(PluginError::init(
            MANIFEST.id,
            format!(
                "`{variable}` does not look like a Stripe secret key (sk_test_/rk_test_/sk_live_/\
                 rk_live_); refusing to boot on a credential of unknown mode"
            ),
        ))
    }
}

/// Which mode a publishable key belongs to.
///
/// # Errors
/// As [`classify_secret`].
pub fn classify_publishable(variable: &str, key: &str) -> PluginResult<RailMode> {
    if key.starts_with("pk_test_") {
        Ok(RailMode::Test)
    } else if key.starts_with("pk_live_") {
        Ok(RailMode::Live)
    } else {
        Err(PluginError::init(
            MANIFEST.id,
            format!("`{variable}` does not look like a Stripe publishable key (pk_test_/pk_live_)"),
        ))
    }
}

/// D81's gate: may `mode` boot for `entity`?
///
/// # Errors
/// The refusal text — naming the entity and what is missing — when a live key is found without
/// both the config permission and the typed acknowledgement.
pub fn live_gate(
    entity: &str,
    mode: RailMode,
    live_allowed: bool,
    ack: Option<&str>,
) -> PluginResult<()> {
    if mode == RailMode::Test {
        return Ok(());
    }
    if !live_allowed {
        return Err(PluginError::init(
            MANIFEST.id,
            format!(
                "live key found for `{entity}` but the entity's configuration does not allow live \
                 mode (`live_allowed: false`) — D81's counsel gate has not lifted"
            ),
        ));
    }
    if ack != Some(LIVE_ACK) {
        return Err(PluginError::init(
            MANIFEST.id,
            format!(
                "live key found for `{entity}` but D81's counsel gate has not been acknowledged: \
                 set {LIVE_ACK_ENV}={LIVE_ACK} once counsel has signed the legal set"
            ),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use ever_now_payments_api::RailMode;

    use super::{LIVE_ACK, classify_publishable, classify_secret, live_gate};

    #[test]
    fn keys_are_classified_by_prefix_and_never_echoed() {
        assert_eq!(
            classify_secret("STRIPE_SECRET_KEY", "sk_test_abc").expect("test"),
            RailMode::Test
        );
        assert_eq!(
            classify_secret("STRIPE_SECRET_KEY", "rk_live_abc").expect("live"),
            RailMode::Live
        );
        let error = classify_secret("STRIPE_SECRET_KEY", "not_a_key_VALUE").expect_err("unknown");
        let message = error.to_string();
        assert!(message.contains("STRIPE_SECRET_KEY"), "{message}");
        assert!(!message.contains("not_a_key_VALUE"), "echoed: {message}");
        assert_eq!(
            classify_publishable("STRIPE_PUBLISHABLE_KEY", "pk_test_x").expect("test"),
            RailMode::Test
        );
        assert!(classify_publishable("STRIPE_PUBLISHABLE_KEY", "sk_test_x").is_err());
    }

    /// The gate: test always boots; live needs BOTH the config permission and the typed literal.
    #[test]
    fn a_live_key_boots_only_with_permission_and_the_typed_acknowledgement() {
        live_gate("e", RailMode::Test, false, None).expect("test mode never needs the gate");
        assert!(live_gate("e", RailMode::Live, false, Some(LIVE_ACK)).is_err());
        assert!(live_gate("e", RailMode::Live, true, None).is_err());
        assert!(live_gate("e", RailMode::Live, true, Some("true")).is_err());
        assert!(live_gate("e", RailMode::Live, true, Some("yes")).is_err());
        // The control: both present, it opens.
        live_gate("e", RailMode::Live, true, Some(LIVE_ACK)).expect("counsel signed");
    }
}
