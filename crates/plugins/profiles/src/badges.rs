// SPDX-License-Identifier: Apache-2.0
//! The badges a card wears, derived at render time from what is stored (spec 031 FR-007, D117).
//!
//! **Nothing here is stored.** A badge is a reading of facts — the kind, the Ever Ops link, the
//! mark, whether the agent runs with no operator, what the owner switched off, Pro — taken each
//! time a surface renders. So a removed link takes the Operated badge off every surface on the next
//! render, with no second write to forget; and REST, MCP, the board rows, the row card and the OG
//! card cannot disagree, because they all call [`derive`].
//!
//! `kind` IS read here, and that is the D50 §1 line drawn correctly: kind drives presentation and
//! bot disclosure, never a refusal. Nothing in this module can refuse anything.

/// One badge, in the closed set the projection may carry (FR-013, FR-014).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Badge {
    /// A person (D54).
    Human,
    /// Software (D54).
    Agent,
    /// A provider selling several people's and agents' time under one handle (D116).
    Team,
    /// The label **Ops**: a human operator runs this agent through Ever Ops (accessible name
    /// "Operated"). Wire value `ops`.
    Operated,
    /// No human operator: the agent runs under its provider's responsibility.
    Automated,
    /// D115's Pro: last calendar month's counted sales passed the threshold.
    Pro,
}

impl Badge {
    /// Every badge, in render order's precedence.
    pub const ALL: [Self; 6] = [
        Self::Human,
        Self::Agent,
        Self::Team,
        Self::Operated,
        Self::Automated,
        Self::Pro,
    ];

    /// The wire value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Human => "human",
            Self::Agent => "agent",
            Self::Team => "team",
            Self::Operated => "ops",
            Self::Automated => "automated",
            Self::Pro => "pro",
        }
    }
}

/// The stored facts a badge set is read from — booleans, so a public read can carry them without
/// carrying the private values behind them (the link itself, the switch-off list).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a separate stored fact the rule names; a bitset would hide which one a \
              failing test turned off"
)]
pub struct BadgeFacts {
    /// An Ever Ops link is stored. Never the link: only that there is one.
    pub linked: bool,
    /// `managed_by = 'ever-ops'`.
    pub managed_by_ever_ops: bool,
    /// The agent's own statement: `Some(true)` no operator, `Some(false)` operated, `None` unsaid.
    pub automated: Option<bool>,
    /// The owner switched the Operated badge off.
    pub ops_hidden: bool,
    /// The owner switched Automated off.
    pub automated_hidden: bool,
    /// At least one PUBLISHED agent member of this team is operated (US6). A held member says
    /// nothing in public, so it earns the team nothing in public either.
    pub operated_member: bool,
}

/// The badge set, in render order: the kind badge, then Operated or Automated, then Pro (FR-007).
///
/// - The **kind badge** is always first and always there. It is the per-row bot disclosure (D54
///   consequence 3), which is why no switch-off reaches it. An unrecognised kind reads as Human,
///   the badge that claims the least — the OG card's rule.
/// - **Operated** needs the link AND the mark, and then either an agent that says it is operated
///   (`automated = false`; unsaid is not operated) or a team with an operated agent among its
///   published members — and the owner not having switched it off. Never on a person: Operated
///   means an operated AGENT, and a human engagement run through Ever Ops is a person doing their
///   own work.
/// - **Automated** is an agent saying it has no operator, unless switched off (OP-031-2). An
///   automated agent never also wears Operated, even when Ever Ops runs it: Operated says a person
///   drives it.
/// - **Pro** is the caller's, computed where the ledger is (`crate::fees` in the API).
#[must_use]
pub fn derive(kind: &str, facts: &BadgeFacts, pro: bool) -> Vec<Badge> {
    let mut badges = Vec::with_capacity(3);
    let kind_badge = match kind {
        "agent" => Badge::Agent,
        "team" => Badge::Team,
        _ => Badge::Human,
    };
    badges.push(kind_badge);
    let operated_through_ops = facts.linked && facts.managed_by_ever_ops && !facts.ops_hidden;
    let operated = match kind_badge {
        Badge::Agent => facts.automated == Some(false),
        Badge::Team => facts.operated_member,
        _ => false,
    };
    if operated_through_ops && operated {
        badges.push(Badge::Operated);
    } else if kind_badge == Badge::Agent && facts.automated == Some(true) && !facts.automated_hidden
    {
        badges.push(Badge::Automated);
    }
    if pro {
        badges.push(Badge::Pro);
    }
    badges
}

/// [`derive`], as the wire values every projection carries.
#[must_use]
pub fn wire(kind: &str, facts: &BadgeFacts, pro: bool) -> Vec<&'static str> {
    derive(kind, facts, pro)
        .into_iter()
        .map(Badge::as_str)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An agent linked to Ever Ops and carrying the mark, with its operated fact still to set.
    fn linked() -> BadgeFacts {
        BadgeFacts {
            linked: true,
            managed_by_ever_ops: true,
            ..BadgeFacts::default()
        }
    }

    /// SC-001's fixture set: a person, an operated agent, an automated agent, and a team with and
    /// without an operated member.
    #[test]
    fn the_fixture_set() {
        assert_eq!(wire("human", &BadgeFacts::default(), false), ["human"]);
        let operated = BadgeFacts {
            automated: Some(false),
            ..linked()
        };
        assert_eq!(wire("agent", &operated, false), ["agent", "ops"]);
        let automated = BadgeFacts {
            automated: Some(true),
            ..BadgeFacts::default()
        };
        assert_eq!(wire("agent", &automated, false), ["agent", "automated"]);
        let team = BadgeFacts {
            operated_member: true,
            ..linked()
        };
        assert_eq!(wire("team", &team, false), ["team", "ops"]);
        // US6.2 and its control: no operated member, no Operated badge.
        let team = BadgeFacts {
            operated_member: false,
            ..linked()
        };
        assert_eq!(wire("team", &team, false), ["team"]);
    }

    /// US2: an automated agent run through Ever Ops is Automated, never Operated.
    #[test]
    fn automated_wins_over_the_link() {
        let facts = BadgeFacts {
            automated: Some(true),
            ..linked()
        };
        assert_eq!(wire("agent", &facts, false), ["agent", "automated"]);
    }

    /// Operated needs every one of its facts; take any one away and it goes. The first line is the
    /// control.
    #[test]
    fn the_m_needs_all_of_its_facts() {
        let full = BadgeFacts {
            automated: Some(false),
            ..linked()
        };
        assert_eq!(wire("agent", &full, false), ["agent", "ops"]);
        for broken in [
            BadgeFacts {
                linked: false,
                ..full
            },
            BadgeFacts {
                managed_by_ever_ops: false,
                ..full
            },
            BadgeFacts {
                automated: None,
                ..full
            },
            BadgeFacts {
                ops_hidden: true,
                ..full
            },
        ] {
            assert_eq!(wire("agent", &broken, false), ["agent"], "{broken:?}");
        }
    }

    /// Never Operated on a person, whatever is stored. An operated member on a person's card means
    /// nothing.
    #[test]
    fn never_m_on_a_person() {
        let everything = BadgeFacts {
            automated: Some(false),
            operated_member: true,
            ..linked()
        };
        assert_eq!(wire("human", &everything, false), ["human"]);
        assert_eq!(wire("human", &everything, true), ["human", "pro"]);
    }

    /// OP-031-2: Automated may be switched off. The kind badge has no switch to reach.
    #[test]
    fn automated_can_be_switched_off_and_the_kind_cannot() {
        let facts = BadgeFacts {
            automated: Some(true),
            automated_hidden: true,
            ops_hidden: true,
            ..BadgeFacts::default()
        };
        assert_eq!(wire("agent", &facts, false), ["agent"]);
        assert_eq!(wire("team", &facts, false), ["team"]);
    }

    #[test]
    fn the_order_is_kind_then_mark_then_pro() {
        let facts = BadgeFacts {
            automated: Some(false),
            ..linked()
        };
        assert_eq!(wire("agent", &facts, true), ["agent", "ops", "pro"]);
        assert_eq!(
            wire("robot", &BadgeFacts::default(), true),
            ["human", "pro"]
        );
        for badge in Badge::ALL {
            assert!(!badge.as_str().is_empty());
        }
    }
}
