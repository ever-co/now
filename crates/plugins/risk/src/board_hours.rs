// SPDX-License-Identifier: Apache-2.0
//! Counted board hours: one buyer may contribute at most half (D10, spec 019 FR-042).
//!
//! # The rule, and why it is arithmetic rather than a flag
//!
//! D10 rules that *"one buyer ≤50% of a seller's counted board hours"*. That is not a check that
//! passes or fails — it is an **allocation**. A seller with one client is not a cheat, and refusing
//! their hours outright would punish the most ordinary freelance arrangement there is. What the rule
//! does is decide how many of their hours COUNT, and the honest answer when one counterparty is the
//! whole of a track record is that the record cannot yet carry the weight a diverse one does.
//!
//! # The allocation, and the one line of algebra behind it
//!
//! Let the per-buyer seconds be `b₁…bₙ`, their total `T`, and the largest `m`. We want the counted
//! total `C ≤ T` such that no buyer contributes more than half of `C`.
//!
//! Every buyer but the largest can contribute in full — together that is `T − m`. The largest may
//! contribute at most as much as all the others combined, or they would exceed half. So:
//!
//! ```text
//! C = T                    when m ≤ T − m   (nobody dominates; everything counts)
//! C = 2 × (T − m)          when m >  T − m   (the leader is trimmed to match the rest)
//! ```
//!
//! Three consequences worth stating out loud, because each is a product decision hiding in a
//! formula:
//!
//! 1. **A single-buyer seller counts zero.** `T − m = 0`, so `C = 0`. Harsh, and correct: one
//!    counterparty paying one seller is precisely the shape a wash trade takes, and no amount of it
//!    is distinguishable from the real thing by looking at the hours alone. Their money, their fees
//!    and their fulfilment are all untouched — FR-041 — and the profile's own track record is a
//!    different number from this one.
//! 2. **`C` is always even in the trimmed case**, so there is no rounding residual to allocate and
//!    no tie to break. That is not luck; it is why the formula is written as `2 × (T − m)` rather
//!    than as a percentage of `T`, which would need a rounding rule and a documented direction.
//! 3. **At most one buyer can ever exceed half**, since two buyers each over `T/2` would sum past
//!    `T`. So "the largest" is unambiguous even when several buyers tie — a tie at the top can only
//!    happen at or below half, where nothing is trimmed. FR-042 asks for explicit tie handling; the
//!    honest answer is that the arithmetic makes ties unreachable, and the test asserts that rather
//!    than implementing a rule that can never fire.
//!
//! # Exact integers, and why that is in the spec
//!
//! FR-042 requires exact integer or rational arithmetic. Seconds are `i64` and every operation here
//! is addition, subtraction, comparison and a doubling — no floats, no percentages, no division. Two
//! runs over the same input give the same answer on any machine, which is what makes a board
//! position reproducible and an appeal answerable.

/// The version this allocation was computed under.
///
/// FR-042 requires the residual and tie rules to be "documented by the definition version", and a
/// projection that cannot say which definition produced it cannot be regenerated or appealed
/// against. It rides on every result rather than living in a comment, so a stored figure carries
/// its own provenance.
pub const DEFINITION_VERSION: &str = "board-hours/1";

/// What one seller's hours came to, and what was left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CountedHours {
    /// The hours that count, in seconds, after the cap.
    pub counted_seconds: i64,
    /// Everything delivered, in seconds, before the cap. The two are equal when nobody dominates.
    pub delivered_seconds: i64,
    /// Seconds the cap removed — `delivered - counted`. Zero when the rule did not bite.
    ///
    /// Carried rather than left to subtraction because it is the number an appeal is ABOUT, and a
    /// seller reading "we counted 40 of your 120 hours" is owed the 80 as a figure we stated rather
    /// than one they derived.
    pub withheld_seconds: i64,
    /// Whether one buyer's share was trimmed. The reason half of FR-041's "visible reason".
    pub capped: bool,
    /// The definition this was computed under — [`DEFINITION_VERSION`].
    pub definition: &'static str,
}

/// Allocates counted board hours from per-buyer delivered seconds.
///
/// `per_buyer` is one entry per DISTINCT buyer — the caller has already summed a buyer's blocks and
/// already excluded linked sales (FR-041), because both of those are questions about identity and
/// this function is only about arithmetic. Order does not matter and is not read.
///
/// Negative entries are treated as zero rather than refused: a negative duration is a defect
/// upstream, and the response to one here must not be to take a seller's whole board position down
/// with a panic. It cannot silently flatter them either — a negative would otherwise reduce `T` and
/// so raise everybody else's permitted share.
#[must_use]
pub fn counted_hours(per_buyer: &[i64]) -> CountedHours {
    let mut delivered: i64 = 0;
    let mut largest: i64 = 0;
    for &seconds in per_buyer {
        let seconds = seconds.max(0);
        delivered = delivered.saturating_add(seconds);
        largest = largest.max(seconds);
    }
    let rest = delivered - largest;
    let counted = if largest <= rest {
        delivered
    } else {
        // `2 × rest` is at most `delivered` exactly when `largest >= rest`, which this branch is.
        rest.saturating_mul(2)
    };
    CountedHours {
        counted_seconds: counted,
        delivered_seconds: delivered,
        withheld_seconds: delivered - counted,
        capped: counted != delivered,
        definition: DEFINITION_VERSION,
    }
}

#[cfg(test)]
mod tests {
    use super::{DEFINITION_VERSION, counted_hours};

    #[test]
    fn a_diverse_seller_counts_every_hour() {
        // Nobody dominates, so the rule does not bite and nothing is withheld. This is the control
        // for every trimming assertion below: a capper that trimmed everybody would satisfy them
        // all and would quietly halve an honest market.
        let got = counted_hours(&[3_600, 3_600, 7_200]);
        assert_eq!(got.counted_seconds, 14_400);
        assert_eq!(got.delivered_seconds, 14_400);
        assert_eq!(got.withheld_seconds, 0);
        assert!(!got.capped);
        assert_eq!(got.definition, DEFINITION_VERSION);
    }

    #[test]
    fn exactly_half_is_allowed_and_a_hair_over_is_not() {
        // The boundary is where a rule written as "≤ 50%" is most often built as "< 50%".
        let at_the_line = counted_hours(&[5_000, 5_000]);
        assert!(!at_the_line.capped, "exactly half was trimmed");
        assert_eq!(at_the_line.counted_seconds, 10_000);

        let over = counted_hours(&[5_001, 4_999]);
        assert!(over.capped, "a buyer over half was not trimmed");
        // The leader is brought down to match the rest: 4_999 each.
        assert_eq!(over.counted_seconds, 9_998);
        assert_eq!(over.withheld_seconds, 2);
    }

    #[test]
    fn one_buyer_alone_counts_nothing_and_that_is_the_rule_rather_than_an_edge_case() {
        // The severe end of D10, stated deliberately: one counterparty paying one seller is exactly
        // the shape a wash trade takes, and the hours alone cannot tell it from the real thing.
        // Their money, fees and fulfilment are untouched — this number is not their earnings.
        let got = counted_hours(&[86_400]);
        assert_eq!(got.counted_seconds, 0);
        assert_eq!(got.delivered_seconds, 86_400);
        assert_eq!(got.withheld_seconds, 86_400);
        assert!(got.capped);
    }

    #[test]
    fn no_buyer_ends_above_half_of_what_was_counted() {
        // The PROPERTY, checked across a spread of shapes rather than on one worked example. This
        // is the thing FR-042 actually requires; the arithmetic above is only how it is achieved.
        let cases: &[&[i64]] = &[
            &[],
            &[0],
            &[1],
            &[1, 1],
            &[1, 2],
            &[100, 1, 1],
            &[7, 7, 7],
            &[1_000_000, 3, 2, 1],
            &[5, 5, 5, 5, 5],
            &[9, 1, 1, 1, 1, 1, 1, 1, 1, 1],
        ];
        for case in cases {
            let got = counted_hours(case);
            let largest = case.iter().copied().max().unwrap_or(0).max(0);
            // What the LEADER actually contributed to the counted total. Everyone else counts in
            // full — that is `rest` — so whatever is left of `counted` is the leader's share.
            //
            // Not `min(largest, counted)`: that is not what the allocation does, and it fails on
            // `[1, 2]` against perfectly correct code. A property test that recomputes the
            // quantity WRONG is indistinguishable from a bug in the thing it checks, and the
            // temptation in that moment is to "fix" the code until the test goes quiet.
            let rest = got.delivered_seconds - largest;
            let leader_share = got.counted_seconds - rest.min(got.counted_seconds);
            assert!(
                leader_share * 2 <= got.counted_seconds,
                "{case:?} left one buyer above half: leader {leader_share} of {got:?}"
            );
            assert!(
                got.counted_seconds <= got.delivered_seconds,
                "{case:?} counted more than was delivered: {got:?}"
            );
            assert!(
                got.counted_seconds >= 0 && got.withheld_seconds >= 0,
                "{case:?} produced a negative: {got:?}"
            );
        }
    }

    #[test]
    fn the_result_is_even_in_the_trimmed_case_so_there_is_no_residual_to_allocate() {
        // Why the formula is `2 × rest` and not a percentage of the total: a percentage needs a
        // rounding rule and a documented direction, and FR-042 would then require both. This shape
        // has neither because it cannot produce a fraction.
        for case in [
            vec![9_999_i64, 1],
            vec![7, 2, 1],
            vec![1_000_003, 5],
            vec![86_401, 3_600, 1],
        ] {
            let got = counted_hours(&case);
            if got.capped {
                assert_eq!(
                    got.counted_seconds % 2,
                    0,
                    "{case:?} produced an odd counted total, so a residual exists: {got:?}"
                );
            }
        }
    }

    #[test]
    fn a_tie_at_the_top_can_only_happen_at_or_below_half() {
        // FR-042 asks for explicit tie handling. The honest answer is that a tie among dominant
        // buyers is UNREACHABLE — two buyers each over half would sum past the total — so there is
        // no rule to implement and this asserts the impossibility rather than pretending otherwise.
        let tied = counted_hours(&[5_000, 5_000, 0]);
        assert!(!tied.capped, "a tie at exactly half was trimmed");

        // Three-way tie: each is a third, well under half.
        let three = counted_hours(&[1_000, 1_000, 1_000]);
        assert!(!three.capped);
        assert_eq!(three.counted_seconds, 3_000);
    }

    #[test]
    fn a_negative_duration_cannot_flatter_anybody() {
        // A negative is a defect upstream. Treated as zero rather than refused, because taking a
        // seller's whole board position down with a panic is a worse answer than ignoring a bad
        // row — but NOT summed as negative, which would shrink the total and so raise everybody
        // else's permitted share.
        let got = counted_hours(&[3_600, -10_000, 3_600]);
        assert_eq!(got.delivered_seconds, 7_200);
        assert!(!got.capped);
    }

    #[test]
    fn an_empty_seller_is_zero_rather_than_a_panic() {
        let got = counted_hours(&[]);
        assert_eq!(got.counted_seconds, 0);
        assert_eq!(got.delivered_seconds, 0);
        assert!(!got.capped, "nothing delivered is not a capped seller");
    }
}
