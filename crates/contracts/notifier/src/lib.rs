// SPDX-License-Identifier: Apache-2.0
//! `ever-now-notifier-api` — the notification-delivery contract (D13).
//!
//! Mail in Ever Now is **data first**: the auth flow and the notify plugin write rows into
//! `mail_outbox` inside the transaction that decided the mail should exist, so a magic link cannot
//! be issued-but-unrecorded and a win cannot be settled-but-untold. This crate is the seam between
//! those rows and the thing that actually delivers them.
//!
//! It is a T1 contract, so it knows nothing about Postgres, HTTP or any provider — a consumer
//! (the worker's drain) and a provider (Resend today, Novu or a self-hosted SMTP relay later) meet
//! here and nowhere else. That is what lets the provider be swapped, or compiled out entirely,
//! without the drain changing.
//!
//! # What the contract deliberately does NOT promise
//!
//! **Exactly-once delivery is the DRAIN's job, not the provider's.** A provider may be asked to
//! send the same [`OutboundMail`] twice — a process that died between the provider accepting and
//! the database recording it must retry, because the alternative is a login link that silently
//! never arrives. The `id` on every mail exists so a provider can make that retry harmless (an
//! idempotency key on the wire); a provider that cannot dedupe should say so in its documentation
//! rather than pretend.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

use std::time::Duration;

use async_trait::async_trait;

/// The service a mail provider plugin provides; a consumer requires this name and never a
/// provider's.
pub const SERVICE_NAME: &str = "mail-delivery";

/// One queued mail, as the drain reads it from `mail_outbox`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundMail {
    /// The `mail_outbox` row id. Stable across retries, so a provider can use it as its
    /// idempotency key and a resend after a crash cannot become a second mail.
    pub id: i64,
    /// The recipient address, exactly as the writer stored it.
    pub to: String,
    /// The subject line.
    pub subject: String,
    /// The plain-text body. Ever Now mails are text: a magic link and a sentence, a slot and a sum.
    pub text: String,
}

/// The provider accepted the mail for delivery.
///
/// "Accepted" is all a transactional mail API ever says synchronously; bounces and rejections
/// arrive later, out of band, and are not this contract's concern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryReceipt {
    /// The provider's own id for the accepted mail, when it gave one. Recorded beside the row so
    /// an operator can find the mail in the provider's console from the database alone.
    pub provider_id: Option<String>,
}

/// Why a send did not succeed — and therefore what the drain should do about it.
///
/// Verdicts and not a status code, for the same reason the job queue's `JobFailure` has two: the
/// decision that matters is "try again later" versus "stop", and a provider is the only party
/// that can tell a rate limit from a malformed address. A drain that retried a `422` every fifteen
/// seconds for ever would be loud and useless; one that gave up on a `503` would lose a login link
/// to a five-minute outage.
///
/// The third verdict, [`Halt`](Self::Halt), exists because the first two are both about **the
/// mail**, and some refusals are about **the caller**: a revoked API key, a suspended account, an
/// exhausted quota. Filed as `Permanent`, a rotated key would give up every queued login link in
/// one pass — ten seconds of bad configuration turned into a queue an operator re-arms by hand.
/// Filed as `Retry`, every row would burn its attempt budget against a provider that was never
/// going to answer differently. Neither is right, because nothing about any row is wrong.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DeliveryError {
    /// The condition is expected to clear on its own: an upstream `5xx`, a rate limit, a timeout,
    /// a connection that never opened. Back off and try again.
    #[error("retryable: {0}")]
    Retry(String),
    /// Nothing about waiting makes this succeed: a rejected address, a refused payload, an
    /// idempotency key already spent on a different payload. Record it and stop **this row**.
    #[error("permanent: {0}")]
    Permanent(String),
    /// The provider turned the **caller** away, not the mail: an unrecognised, revoked or
    /// under-privileged key, a suspended account, a daily or monthly quota spent. The row is
    /// blameless and must not be charged an attempt; the drain stops the pass and holds the
    /// queue until an operator — or the quota clock — fixes the cause.
    #[error("halted: {0}")]
    Halt(String),
}

impl DeliveryError {
    /// The operator-facing reason, whichever variant this is.
    #[must_use]
    pub fn message(&self) -> &str {
        match self {
            Self::Retry(message) | Self::Permanent(message) | Self::Halt(message) => message,
        }
    }
}

/// A mail provider.
///
/// Object-safe by construction: the worker holds `Arc<dyn MailDelivery>` chosen at its
/// composition root, exactly as it holds `Arc<dyn PaymentRail>`, so which provider a deployment
/// sends through is a runtime choice and never a compile-time one.
#[async_trait]
pub trait MailDelivery: Send + Sync {
    /// The provider's name, for logs and for the row that records what sent it.
    fn provider(&self) -> &'static str;

    /// The least time the drain must leave between two consecutive sends.
    ///
    /// Providers rate-limit; Resend's documented default is two requests per second. Draining a
    /// backlog faster than that turns every row past the second into a `429`, a retry, and a
    /// fifteen-second delay — so the provider that knows its limit states it here, and the drain
    /// paces itself instead of learning the limit the expensive way.
    ///
    /// The pacing is **per process**: `N` worker replicas drain at `N` times this rate against
    /// one provider account. The `429`s that produces are classified retryable and ride the
    /// backoff ladder, so nothing is lost — but throughput turns into fifteen-second delays. A
    /// deployment that scales the worker out should widen this by the replica count.
    fn min_interval(&self) -> Duration {
        Duration::ZERO
    }

    /// Sends one mail.
    ///
    /// # Errors
    /// [`DeliveryError::Retry`] when a later attempt may succeed; [`DeliveryError::Permanent`]
    /// when it will not.
    async fn send(&self, mail: &OutboundMail) -> Result<DeliveryReceipt, DeliveryError>;
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use async_trait::async_trait;

    use super::{DeliveryError, DeliveryReceipt, MailDelivery, OutboundMail};

    struct Sink;

    #[async_trait]
    impl MailDelivery for Sink {
        fn provider(&self) -> &'static str {
            "sink"
        }

        async fn send(&self, mail: &OutboundMail) -> Result<DeliveryReceipt, DeliveryError> {
            Ok(DeliveryReceipt {
                provider_id: Some(format!("sink-{}", mail.id)),
            })
        }
    }

    /// The worker stores the provider as a trait object; losing that would surface as a compile
    /// error far from its cause, hence a test that pins it.
    #[tokio::test]
    async fn a_provider_is_dyn_compatible_and_paces_nothing_by_default() {
        let provider: Arc<dyn MailDelivery> = Arc::new(Sink);
        assert_eq!(provider.provider(), "sink");
        assert!(provider.min_interval().is_zero());
        let receipt = provider
            .send(&OutboundMail {
                id: 7,
                to: "a@example.test".to_owned(),
                subject: "s".to_owned(),
                text: "t".to_owned(),
            })
            .await
            .expect("the sink accepts everything");
        assert_eq!(receipt.provider_id.as_deref(), Some("sink-7"));
    }

    #[test]
    fn the_message_is_reachable_whichever_way_a_send_failed() {
        assert_eq!(DeliveryError::Retry("503".to_owned()).message(), "503");
        assert_eq!(DeliveryError::Permanent("422".to_owned()).message(), "422");
        assert_eq!(DeliveryError::Halt("401".to_owned()).message(), "401");
        // The three verdicts are distinguishable by name, since a drain matches on the variant
        // and an operator reads the prefix.
        assert_eq!(DeliveryError::Halt("k".to_owned()).to_string(), "halted: k");
        assert_ne!(
            DeliveryError::Halt("x".to_owned()),
            DeliveryError::Permanent("x".to_owned())
        );
    }
}
