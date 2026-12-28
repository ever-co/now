// SPDX-License-Identifier: Apache-2.0
//! Effects — what a plugin asks the core to do.
//!
//! # The single most important boundary in the system
//!
//! A plugin **proposes**; the core **performs**. A plugin cannot move money, cannot publish an
//! event out of band, and cannot enqueue work directly — it returns a list of [`Effect`]s and the
//! core applies them, inside one transaction, after checking that the plugin declared the
//! capability each one requires.
//!
//! This is what makes "the auction engine is a plugin" safe to say. The auction plugin decides
//! *that* a bid won and *what* the money movement should be; it never executes the movement, so a
//! bug in it cannot produce an unbalanced ledger, a payment without a record, or an event
//! announcing something that did not happen.
//!
//! # Why proposing is not the dangerous act
//!
//! Constructing a [`ever_now_core::MoneyCommand`] is deliberately unrestricted. Making the constructor
//! private would be security theatre: the plugin is compiled into the same binary and could build
//! the value regardless. The guarantee is not "a plugin cannot describe a money movement" — it is
//! **"only the core can apply one, and only for a plugin that declared `MoneyPropose`"**. The
//! check is at the point of application, which is the only place it cannot be bypassed.
//!
//! # Testability, which is the quiet benefit
//!
//! Because a plugin returns a description of what should happen rather than doing it, most plugin
//! logic is testable with no database, no gateway and no runtime: call the function, assert on the
//! effects. The auction engine's rules can be tested exhaustively without a single row existing.

use ever_now_core::{JobSpec, MoneyCommand, PendingEvent};

use crate::manifest::Capability;

/// Something a plugin asks the core to do.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Effect {
    /// Move money. Applied by the ledger, never by the plugin.
    Money(MoneyCommand),
    /// Publish a committed fact, via the transactional outbox.
    Event(PendingEvent),
    /// Enqueue deferred work.
    Job(JobSpec),
}

impl Effect {
    /// The capability a plugin must declare before the core will apply this effect.
    #[must_use]
    pub const fn required_capability(&self) -> Capability {
        match self {
            Self::Money(_) => Capability::MoneyPropose,
            // Publishing is not separately gated: an event is a statement about something the
            // plugin already did within its own schema, and the outbox makes it true-by-commit.
            // Gating it would add ceremony without removing a risk.
            Self::Event(_) => Capability::DbOwnSchema,
            Self::Job(_) => Capability::JobsEnqueue,
        }
    }

    /// Whether this effect touches money, and therefore deserves review and an audit trail.
    #[must_use]
    pub const fn is_money(&self) -> bool {
        matches!(self, Self::Money(_))
    }
}

/// The effects one action produced, in the order the plugin asked for them.
///
/// Order is preserved because money effects are not commutative: a capture followed by a transfer
/// is not the same as a transfer followed by a capture, and the second would be transferring money
/// that has not arrived.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Effects(Vec<Effect>);

impl Effects {
    /// No effects — a read, or an action that decided to do nothing.
    #[must_use]
    pub const fn none() -> Self {
        Self(Vec::new())
    }

    /// Adds an effect.
    #[must_use]
    pub fn with(mut self, effect: Effect) -> Self {
        self.0.push(effect);
        self
    }

    /// Proposes a money movement.
    #[must_use]
    pub fn money(self, command: MoneyCommand) -> Self {
        self.with(Effect::Money(command))
    }

    /// Publishes a committed fact.
    #[must_use]
    pub fn event(self, event: PendingEvent) -> Self {
        self.with(Effect::Event(event))
    }

    /// Enqueues deferred work.
    #[must_use]
    pub fn job(self, job: JobSpec) -> Self {
        self.with(Effect::Job(job))
    }

    /// The effects, in order.
    #[must_use]
    pub fn as_slice(&self) -> &[Effect] {
        &self.0
    }

    /// How many effects.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether there are none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The capabilities this set requires, for the core to check in one pass.
    pub fn required_capabilities(&self) -> impl Iterator<Item = Capability> + '_ {
        self.0.iter().map(Effect::required_capability)
    }

    /// Checks every effect against what the plugin declared.
    ///
    /// Called by the core **before applying anything**, so a set containing one forbidden effect
    /// applies none of them — a partially-applied action is the worst outcome available.
    ///
    /// # Errors
    /// [`crate::PluginError::Forbidden`] naming the first capability the plugin lacks.
    pub fn check_permitted(
        &self,
        plugin: crate::PluginId,
        declared: &[Capability],
    ) -> crate::PluginResult<()> {
        for capability in self.required_capabilities() {
            if !declared.contains(&capability) {
                return Err(crate::PluginError::Forbidden {
                    plugin: plugin.to_string(),
                    capability,
                });
            }
        }
        Ok(())
    }
}

impl FromIterator<Effect> for Effects {
    fn from_iter<T: IntoIterator<Item = Effect>>(iter: T) -> Self {
        Self(iter.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use ever_now_core::{Currency, Money, MoneyCommand, PendingEvent};
    use serde_json::json;

    use super::{Capability, Effect, Effects};
    use crate::{PluginError, PluginId};

    const AUCTION: PluginId = PluginId::new("auction");

    fn capture() -> MoneyCommand {
        MoneyCommand::Capture {
            hold_id: Some("hold_1".into()),
            payer: "buyer-1".into(),
            amount: Money::from_minor(11_000, Currency::Usd),
            idempotency_key: "bid-01J9".into(),
            rail_ref: None,
        }
    }

    #[test]
    fn a_plugin_that_declared_money_propose_may_propose() {
        let effects = Effects::none().money(capture()).event(PendingEvent::new(
            "profile:maria",
            "time.bid_won",
            json!({}),
        ));

        effects
            .check_permitted(
                AUCTION,
                &[Capability::MoneyPropose, Capability::DbOwnSchema],
            )
            .expect("both capabilities declared");
    }

    /// The boundary that matters: without the capability, the money effect is refused.
    #[test]
    fn a_plugin_without_money_propose_is_refused() {
        let effects = Effects::none().money(capture());
        let error = effects
            .check_permitted(AUCTION, &[Capability::DbOwnSchema, Capability::PublicPage])
            .expect_err("MoneyPropose was not declared");

        assert!(
            matches!(
                error,
                PluginError::Forbidden {
                    capability: Capability::MoneyPropose,
                    ..
                }
            ),
            "got {error:?}"
        );
    }

    /// One forbidden effect must stop the whole set. A partially-applied action — money moved,
    /// event not published — is worse than either applying all of it or none of it.
    #[test]
    fn one_forbidden_effect_refuses_the_entire_set() {
        let effects = Effects::none()
            .event(PendingEvent::new("t", "x", json!({})))
            .money(capture())
            .event(PendingEvent::new("t", "y", json!({})));

        assert!(
            effects
                .check_permitted(AUCTION, &[Capability::DbOwnSchema])
                .is_err(),
            "the permitted effects around it must not make the set permitted"
        );
    }

    /// Money effects are not commutative: capturing then transferring is not the same as
    /// transferring then capturing, and the second moves money that has not arrived.
    #[test]
    fn order_is_preserved() {
        let effects = Effects::none()
            .money(capture())
            .money(MoneyCommand::Transfer {
                payee: "seller-1".into(),
                amount: Money::from_minor(9_000, Currency::Usd),
                source_capture: "ch_1".into(),
                idempotency_key: "payout-01J9".into(),
            });

        let kinds: Vec<bool> = effects.as_slice().iter().map(Effect::is_money).collect();
        assert_eq!(kinds, vec![true, true]);
        match effects.as_slice() {
            [
                Effect::Money(MoneyCommand::Capture { .. }),
                Effect::Money(MoneyCommand::Transfer { .. }),
            ] => {}
            other => panic!("order was not preserved: {other:?}"),
        }
    }

    #[test]
    fn an_action_may_legitimately_do_nothing() {
        let effects = Effects::none();
        assert!(effects.is_empty());
        effects
            .check_permitted(AUCTION, &[])
            .expect("no effects needs no capability");
    }
}
