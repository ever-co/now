// SPDX-License-Identifier: Apache-2.0
//! A screen that answers a value you chose — the seam's own test double.
//!
//! The payments contract already established the argument (`payments-fake`): *"the seam is not a
//! seam until it is tested"*. A moderation contract with exactly one implementation, which needs a
//! network and a credential, is a contract nobody can exercise.
//!
//! 🛑 **The composition root never constructs one.** `crates/api/src/plugins.rs` builds the real
//! screen from the gateway and the policy; the only way a [`FixedScreen`] reaches a running server
//! is the loopback-tied `EVER_NOW_MODERATION_ALLOW_ALL` door, which refuses to boot on a reachable
//! address — the same posture, and the same refusal, as `EVER_NOW_DEV_MAIL`.

use async_trait::async_trait;

use crate::{ModerationScreen, ScreenRequest, Verdict};

/// A screen that returns the same verdict for everything, and counts what it was asked.
#[derive(Debug)]
pub struct FixedScreen {
    verdict: Verdict,
    calls: std::sync::atomic::AtomicUsize,
}

impl FixedScreen {
    /// A screen that answers with `verdict`.
    #[must_use]
    pub const fn new(verdict: Verdict) -> Self {
        Self {
            verdict,
            calls: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// A screen that passes everything.
    #[must_use]
    pub const fn pass() -> Self {
        Self::new(Verdict::Pass)
    }

    /// How many submissions it has been asked about.
    ///
    /// The count is what makes "this surface is screened" checkable: a test that only asserted the
    /// outcome would pass against a surface that publishes without asking anybody.
    #[must_use]
    pub fn calls(&self) -> usize {
        self.calls.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[async_trait]
impl ModerationScreen for FixedScreen {
    async fn screen(&self, _request: &ScreenRequest) -> Verdict {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.verdict.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::FixedScreen;
    use crate::{Category, ModerationScreen as _, ScreenRequest, Surface, Verdict};

    #[tokio::test]
    async fn it_answers_what_it_was_built_with_and_counts_the_asking() {
        let screen = FixedScreen::new(Verdict::Fail {
            categories: vec![Category::FraudOrSpam],
        });
        assert_eq!(screen.calls(), 0);
        let verdict = screen
            .screen(&ScreenRequest::new(
                Surface::ProfileBio,
                "account",
                "a",
                "x",
            ))
            .await;
        assert!(!verdict.publishes());
        assert_eq!(screen.calls(), 1);

        let passing = FixedScreen::pass();
        assert!(
            passing
                .screen(&ScreenRequest::new(
                    Surface::ProfileBio,
                    "account",
                    "a",
                    "x"
                ))
                .await
                .publishes(),
            "the control: the double can also say yes, so the refusal above is the verdict it was \
             given rather than the double refusing everything"
        );
    }
}
