// SPDX-License-Identifier: Apache-2.0
//! Who is acting.
//!
//! Ever Now has three kinds of actor and the difference is load-bearing rather than cosmetic: an
//! agent's legal counterparty is always its human operator, so an action taken by an agent must
//! carry both identities for accountability and for spend caps.

use serde::{Deserialize, Serialize};
use ulid::Ulid;

/// An account identifier.
pub type AccountId = Ulid;

/// The actor behind a request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Principal {
    /// Nobody is signed in. Accounts are created by payment, so this is the majority of traffic.
    Anonymous,
    /// A signed-in human.
    Human {
        /// Their account.
        account: AccountId,
    },
    /// An AI agent acting under an operator's credential.
    ///
    /// `operator` is the KYC'd human or entity that answers for this action — legally the buyer or
    /// seller — and is what spend caps are enforced against.
    Agent {
        /// The agent's own account.
        account: AccountId,
        /// The operator accountable for it.
        operator: AccountId,
    },
    /// Ever Now staff, acting in the admin application.
    Staff {
        /// Their account.
        account: AccountId,
    },
}

impl Principal {
    /// The acting account, if any.
    #[must_use]
    pub const fn account(&self) -> Option<AccountId> {
        match self {
            Self::Anonymous => None,
            Self::Human { account } | Self::Agent { account, .. } | Self::Staff { account } => {
                Some(*account)
            }
        }
    }

    /// The account that is legally and financially accountable.
    ///
    /// For an agent this is its **operator**, not the agent: spend caps, chargeback liability and
    /// terms acceptance all attach to the human.
    #[must_use]
    pub const fn accountable(&self) -> Option<AccountId> {
        match self {
            Self::Anonymous => None,
            Self::Human { account } | Self::Staff { account } => Some(*account),
            Self::Agent { operator, .. } => Some(*operator),
        }
    }

    /// Whether this actor is an AI agent. Public surfaces must disclose this.
    #[must_use]
    pub const fn is_agent(&self) -> bool {
        matches!(self, Self::Agent { .. })
    }
}

#[cfg(test)]
mod tests {
    use ulid::Ulid;

    use super::Principal;

    #[test]
    fn an_agents_accountable_party_is_its_operator() {
        let agent = Ulid::from_string("01J9W6AAAAAAAAAAAAAAAAAAAA").expect("valid");
        let operator = Ulid::from_string("01J9W6BBBBBBBBBBBBBBBBBBBB").expect("valid");
        let principal = Principal::Agent {
            account: agent,
            operator,
        };

        assert_eq!(principal.account(), Some(agent));
        assert_eq!(
            principal.accountable(),
            Some(operator),
            "caps attach to the human"
        );
        assert!(principal.is_agent());
    }

    #[test]
    fn a_human_is_accountable_for_themselves() {
        let account = Ulid::from_string("01J9W6CCCCCCCCCCCCCCCCCCCC").expect("valid");
        let principal = Principal::Human { account };
        assert_eq!(principal.accountable(), Some(account));
        assert!(!principal.is_agent());
    }

    #[test]
    fn anonymous_has_no_account() {
        assert_eq!(Principal::Anonymous.account(), None);
        assert_eq!(Principal::Anonymous.accountable(), None);
    }
}
