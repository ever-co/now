// SPDX-License-Identifier: Apache-2.0
//! **What a seller IS, and the one board that follows from it (D54, D62, D118).**
//!
//! The precedence every projection reads ([`reconcile`], fed by [`effective`]), and the one rule
//! in which it decides something rather than describes it: which board a seller may buy rank on
//! ([`board_refusal`]). `ever_now_api::seller_kind` re-exports the precedence and composes the
//! projections from it; the module documentation there tells the story of why it exists.
//!
//! # Why here, in the checkout crate
//!
//! Because the board rule has three callers and the last of them is not in the API. The claim
//! lane and the checkout intent judge a claim before any money moves; the **booking** places it,
//! after the payment, from whatever the intent stored — and the booking runs in both binaries (the
//! API's webhook and the worker's sweep book through [`crate::booking`]). A rule judged only at
//! the intent is a rule about the seller as they were when the sheet opened: a card-less seller
//! could prepare a `human` claim, declare `team`, then pay, and the webhook would book a human
//! board row for a declared team. One implementation, callable by both binaries, is this one.
//!
//! The two reads compose two plugins (`p_profiles.profile`, `p_ranks.tenure`) through each one's
//! own store functions, which is what a T5 crate may do and a plugin may not (T4: no sibling
//! edges). D50 is untouched: the boards are the one place `kind` decides, and nothing on the
//! validator path (the floor, the ladder, the auction, the ledger) calls into this module.

use ever_now_core::{EverNowError, Result};
use ever_now_plugin_profiles::members::TEAM;
use serde::Serialize;
use sqlx::PgConnection;
use time::OffsetDateTime;

/// A seller who sells their own time (D54).
pub const HUMAN: &str = "human";
/// A seller that is software (D54).
pub const AGENT: &str = "agent";

/// Where a resolved kind came from — carried onto the wire, because "the seller says so" and
/// "the boards have been saying so" are different strengths of claim and a machine reader is
/// entitled to tell them apart (D62's traceability table).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// The seller's own card. Write-once, and the authority.
    Declared,
    /// The segment of the first board they paid onto — what every row of that board has shown.
    Boards,
}

impl Source {
    /// The wire spelling, matching [`Source`]'s own serialization.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Declared => "declared",
            Self::Boards => "boards",
        }
    }
}

/// A resolved kind, with its provenance and the moment it started being true in public.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kind {
    /// `human`, `agent` or `team`, as stored.
    pub kind: String,
    /// Which of the two statements above this came from.
    pub source: Source,
    /// When the boards first said it. `None` for a declaration — a card carries no such moment,
    /// and inventing `updated_at` for it would date the last edit rather than the declaration.
    pub since: Option<OffsetDateTime>,
}

/// The precedence, as a function of the two facts and nothing else.
///
/// Separated from the reads so the rule is legible and so a test can drive every arm of it
/// without standing up Postgres, a session and a claim — the same argument the API's
/// `profiles::resolve_declared_kind` makes for itself.
///
/// The empty string is treated as absent on both inputs: the board's `SellerCard` already spells
/// "this seller declared nothing" that way, and a blank species reaching a public surface would be
/// worse than the honest `None`.
#[must_use]
pub fn reconcile(
    declared: Option<&str>,
    disclosed: Option<(&str, OffsetDateTime)>,
) -> Option<Kind> {
    if let Some(declared) = declared.filter(|value| !value.trim().is_empty()) {
        return Some(Kind {
            kind: declared.to_owned(),
            source: Source::Declared,
            since: None,
        });
    }
    disclosed
        .filter(|(market, _)| !market.trim().is_empty())
        .map(|(market, since)| Kind {
            kind: market.to_owned(),
            source: Source::Boards,
            since: Some(since),
        })
}

/// The seller's kind as every projection should state it, or `None` when nobody has said.
///
/// Two reads, both by primary-key prefix: the card (`p_profiles.profile` by handle) and the
/// oldest tenure row (`p_ranks.tenure` by its `seller` prefix). Composed HERE rather than inside
/// either plugin, because a plugin that read the other's table would be the sibling edge T4
/// forbids — the same reason the API's `profiles::public_profile` composes `ranks`, `offer` and
/// `track` at its layer.
///
/// # Errors
/// [`EverNowError::Upstream`] when either store is unreachable. The caller decides whether that is
/// fatal: on the market payload it is not — a seller's page is worth more than its badge — and the
/// API's `seller_kind::effective_or_silent` is that decision written down. On every path that
/// decides a board it is fatal.
pub async fn effective(conn: &mut PgConnection, handle: &str) -> Result<Option<Kind>> {
    let card = ever_now_plugin_profiles::store::profile(&mut *conn, handle).await?;
    let declared = card.as_ref().map(|(card, _)| card.kind.clone());
    let disclosed = ever_now_plugin_ranks::first_disclosed_market(&mut *conn, handle).await?;
    Ok(reconcile(
        declared.as_deref(),
        disclosed
            .as_ref()
            .map(|(market, since)| (market.as_str(), *since)),
    ))
}

/// The key [`hold`] serialises on: one per handle, in a namespace no other lock in this codebase
/// uses (the ledger tail, a board-day, a workspace creation each spell their own).
#[must_use]
pub fn hold_key(handle: &str) -> String {
    format!("seller-kind:{handle}")
}

/// **Serialises, for the rest of the caller's transaction, every decision taken from this seller's
/// kind against every write that could change it.**
///
/// The board rule reads two facts and a claim writes one of them (`p_ranks.tenure`), while the
/// card's writers write the other (`p_profiles.profile.kind`) after judging it against the first.
/// Without a common lock, each side can judge against a world the other is about to change: a
/// booking reads "no card, no tenure", accepts `human` and places the claim while a profile save
/// that read "no tenure" a moment earlier commits `team` — a declared team on the human board, the
/// very state the rule exists to make impossible.
///
/// An advisory lock on the handle, not `SELECT … FOR UPDATE`, because the seller who matters has
/// no row to lock: a card-less, unranked seller is exactly the one who may still declare anything,
/// and `FOR UPDATE` on a card that does not exist locks nothing (the same reason `place_claim`
/// locks its board-day rather than a claim row). Transaction-scoped, so it is released by the
/// commit or rollback that ends the decision and cannot leak past it.
///
/// Holding it is half of the protocol. Every holder **re-reads** the facts after taking it — under
/// `READ COMMITTED` each statement sees what committed before it — so whichever transaction is
/// second judges the first one's write: the booking and the claim lane re-run [`board_refusal`],
/// and the card's save (`save_profile_for`, behind `PUT /v1/my/profile` and the workspace console)
/// judges the kind it is about to write against the card and the boards again. Staff's
/// `correct_kind` judges nothing against the boards — overriding them is what a correction is for —
/// but reads what the public is being told under the lock, so its audit's `before` and FR-005's
/// team-move check describe the seller as a booking in flight left them.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn hold(conn: &mut PgConnection, handle: &str) -> Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(hold_key(handle))
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    Ok(())
}

/// **A seller buys rank on the board of what they are, and on no other** (D54.1, amended by D118
/// from two boards to three) — the rule every door onto the boards applies: the direct claim lane,
/// the checkout intent ([`crate::prepare`]) and the booking that places what the intent prepared.
///
/// Returns the refusal to show, or `None` when the claim may proceed.
///
/// D54 makes the boards **disjoint**, and the read path discloses each row's species from the
/// seller's own card. Without this refusal that read fix alone would only make the wrong row
/// render honestly: an agent could still pay $500 onto the human board and sit at #1 of it
/// wearing an "agent" badge, which is not what disjoint means. The message names the value to send
/// instead so a caller can retry without guessing.
///
/// Judged against what the seller EFFECTIVELY is, not against their card alone. "A seller with no
/// card has declared nothing, so nothing can disagree" is true of the card and false of the
/// product: a card-less seller who has already bought onto one board has been described by every
/// row of it ever since, and letting them buy another would put one
/// seller on two disjoint boards wearing two species.
///
/// A seller nobody has described at all is still accepted on the human and the agent board, which
/// is what keeps the seeded corpus and every fixture claiming freely: the refusal is about
/// contradicting a public statement, not about needing permission to make a first one.
///
/// **The Teams board is the exception** (spec 032 OP-032-1, FR-004): a team is a declaration with
/// a member list behind it (spec 030), and neither a claim nor a board history can make one. So
/// `team` takes a **declared** team and nothing else — not a seller nobody has described, and not
/// a card-less seller whose only team statement is tenure (the seeded corpus mints exactly those,
/// and before this arm one could keep buying the Teams board without ever declaring a team, which
/// the spec's edge case calls impossible). That seller is told to declare whichever board it
/// names: sent to `team` by the wrong-board refusal and back again by this one, it would bounce
/// between two refusals and never be told what to do. A declared team takes `team` and nothing
/// else, by the wrong-board arm: its kind is `team`.
///
/// The market's vocabulary is checked last, after the seller, so a seller who named a board that
/// does not exist is still told which one is theirs.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn board_refusal(
    conn: &mut PgConnection,
    seller: &str,
    market: &str,
) -> Result<Option<String>> {
    let resolved = effective(conn, seller).await?;
    Ok(refusal(seller, resolved.as_ref(), market))
}

/// [`board_refusal`] as a function of what the seller resolved to — the whole rule, testable
/// without a database.
#[must_use]
pub fn refusal(seller: &str, resolved: Option<&Kind>, market: &str) -> Option<String> {
    match resolved {
        Some(resolved) if resolved.kind == TEAM && resolved.source != Source::Declared => {
            return Some(format!(
                "declare your team first: a team board lists teams, and `{seller}` ranks on it \
                 without ever having declared itself one. Save your profile as a team \
                 (`\"kind\": \"team\"`), then claim `\"market\": \"team\"`."
            ));
        }
        Some(resolved) if resolved.kind != market => return Some(wrong_board(seller, resolved)),
        None if market == TEAM => {
            return Some(format!(
                "declare your team first: a team board lists teams, and `{seller}` has not \
                 declared what it is. Save your profile as a team and claim again, or claim \
                 `\"market\": \"human\"` or `\"market\": \"agent\"`."
            ));
        }
        _ => {}
    }
    (!ever_now_plugin_ranks::is_market(market)).then(|| {
        "market is `human`, `agent` or `team`: those are the three boards rank is bought on"
            .to_owned()
    })
}

/// The refusal for a claim on the board of another kind (D54.1), worded for what the seller
/// effectively is.
fn wrong_board(seller: &str, resolved: &Kind) -> String {
    let kind = resolved.kind.as_str();
    // The two provenances need different sentences: a seller who typed the word and a seller
    // who only ever bought a board are owed different explanations of the same "no".
    let because = if resolved.since.is_some() {
        "that is the board you already rank on, and every row of it says so"
    } else {
        "that is what you declared when you started selling"
    };
    // "an agent", not "a agent": the sentence is read by a person, whichever kind it names.
    let article = if kind.starts_with(['a', 'e', 'i', 'o', 'u']) {
        "an"
    } else {
        "a"
    };
    format!(
        "`{seller}` is {article} {kind} here, because {because}. Rank is bought on the {kind} \
         board (send `\"market\": \"{kind}\"`). The boards are disjoint: a seller ranks on the \
         one that matches what they are."
    )
}

fn upstream(error: impl core::fmt::Display) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{AGENT, HUMAN, Kind, Source, reconcile, refusal};
    use time::OffsetDateTime;

    fn at(unix: i64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(unix).expect("a timestamp")
    }

    #[test]
    fn a_declaration_outranks_the_boards() {
        let resolved = reconcile(Some(AGENT), Some((HUMAN, at(1_700_000_000))))
            .expect("a seller who declared something has a kind");
        assert_eq!(resolved.kind, AGENT);
        assert_eq!(resolved.source, Source::Declared);
        // The control: the same boards, with the declaration taken away, answer the other way.
        // Without it this test would pass over an implementation that ignored `disclosed`
        // entirely, which is half the bug it is here to hold.
        let fallback = reconcile(None, Some((HUMAN, at(1_700_000_000))))
            .expect("a ranked seller has a disclosed kind");
        assert_eq!(fallback.kind, HUMAN);
        assert_eq!(fallback.source, Source::Boards);
        assert_eq!(fallback.since, Some(at(1_700_000_000)));
    }

    #[test]
    fn a_seller_nobody_has_described_stays_undescribed() {
        assert_eq!(reconcile(None, None), None);
        // Blank is absent, not a species: `SellerCard::default()` spells "declared nothing" as
        // the empty string, and a projection that rendered it would print an empty badge.
        assert_eq!(reconcile(Some("  "), None), None);
        assert_eq!(reconcile(None, Some(("", at(1)))), None);
        // The control on all three: give it something real and it answers.
        assert_eq!(
            reconcile(Some(HUMAN), None).map(|kind| kind.kind),
            Some(HUMAN.to_owned())
        );
    }

    fn declared(kind: &str) -> Kind {
        Kind {
            kind: kind.to_owned(),
            source: Source::Declared,
            since: None,
        }
    }

    fn ranked(kind: &str) -> Kind {
        Kind {
            kind: kind.to_owned(),
            source: Source::Boards,
            since: Some(at(1_700_000_000)),
        }
    }

    /// Spec 032 FR-004 / OP-032-1: the Teams board takes a DECLARED team. A seller nobody has
    /// described and a card-less seller whose only team statement is tenure are both refused on
    /// it; the control is the declared team, accepted on `team` and refused anywhere else.
    #[test]
    fn the_teams_board_takes_a_declared_team_and_nothing_else() {
        let none = refusal("bare", None, "team").expect("nobody described is refused");
        assert!(none.starts_with("declare your team first"), "{none}");
        let tenure = refusal("crew", Some(&ranked("team")), "team")
            .expect("a team only the boards describe is refused");
        assert!(tenure.starts_with("declare your team first"), "{tenure}");
        assert_eq!(refusal("crew", Some(&declared("team")), "team"), None);
        let other = refusal("crew", Some(&declared("team")), HUMAN).expect("refused");
        assert!(other.contains(r#""market": "team""#), "{other}");
    }

    /// A card-less seller only tenure calls a team is told to declare on EVERY board it names, so
    /// it is never sent to `team` by one refusal and back by the next. The control: a seller the
    /// boards call a human is still sent to its own board, in the wrong-board sentence.
    #[test]
    fn a_team_only_the_boards_describe_is_told_to_declare_whatever_it_names() {
        for market in [HUMAN, AGENT, "team", "robot"] {
            let words = refusal("crew", Some(&ranked("team")), market).expect("refused");
            assert!(
                words.starts_with("declare your team first"),
                "{market}: {words}"
            );
            assert!(words.contains(r#""kind": "team""#), "{market}: {words}");
        }
        let solo = refusal("solo", Some(&ranked(HUMAN)), "team").expect("refused");
        assert!(solo.contains("already rank on"), "{solo}");
        assert!(!solo.starts_with("declare"), "{solo}");
    }

    /// Unchanged for the other two boards: a seller nobody described claims either, and a seller
    /// the boards describe claims theirs and is sent to it from the other.
    #[test]
    fn the_human_and_agent_boards_behave_as_before() {
        assert_eq!(refusal("bare", None, HUMAN), None);
        assert_eq!(refusal("bare", None, AGENT), None);
        assert_eq!(refusal("solo", Some(&ranked(HUMAN)), HUMAN), None);
        let crossed = refusal("solo", Some(&ranked(HUMAN)), AGENT).expect("refused");
        assert!(crossed.contains("already rank on"), "{crossed}");
        let declared_agent = refusal("bot", Some(&declared(AGENT)), HUMAN).expect("refused");
        assert!(
            declared_agent.contains("is an agent here"),
            "{declared_agent}"
        );
        // The vocabulary last: a board that does not exist, for a seller nothing else refuses.
        let robot = refusal("bare", None, "robot").expect("refused");
        assert!(robot.contains("three boards"), "{robot}");
    }
}
