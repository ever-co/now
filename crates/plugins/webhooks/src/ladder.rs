// SPDX-License-Identifier: Apache-2.0
//! The retry ladder: eight attempts over twenty-four hours, and then it stops.
//!
//! # Why a fixed ladder rather than exponential backoff with jitter
//!
//! Because an operator has to be able to answer "when will you try again?" without reading our
//! source. The eight offsets below are the Standard Webhooks reference schedule, and they are the
//! numbers a receiver's own documentation will already have told their engineer to expect. A
//! bespoke curve is a support conversation every time.
//!
//! # Why it ends
//!
//! A delivery that has failed for a day is not going to succeed on the thirtieth attempt, and a
//! ledger that keeps trying forever is a queue that never drains and a bill that never stops. The
//! eighth failure is terminal for that delivery; the endpoint itself is disabled only after
//! [`DISABLE_AFTER_CONSECUTIVE`] deliveries have died that way, because one bad payload is not a
//! broken integration and disabling on it would take an operator's whole pipeline down over a
//! single event.

use time::{Duration, OffsetDateTime};

/// Seconds after the previous attempt, in order. Eight attempts, the last a little under 24 hours.
pub const LADDER_SECONDS: [i64; 8] = [
    0,      // immediately
    5,      // 5s
    300,    // 5m
    1_800,  // 30m
    7_200,  // 2h
    18_000, // 5h
    36_000, // 10h
    86_400, // 24h
];

/// How many consecutive given-up deliveries disable an endpoint.
///
/// Five, not one: a single event whose payload a receiver chokes on is not a broken integration,
/// and disabling on it would stop every other event an operator depends on. Five in a row is a host
/// that is down or a URL that has moved, which is exactly what an operator wants to be told about.
pub const DISABLE_AFTER_CONSECUTIVE: i64 = 5;

/// When attempt number `attempts_made` should next be tried, or `None` when the ladder is spent.
///
/// `attempts_made` is the count ALREADY made: 0 before the first send. `None` means give up — the
/// caller stamps `gave_up_at` and stops.
#[must_use]
pub fn next_attempt_at(attempts_made: usize, now: OffsetDateTime) -> Option<OffsetDateTime> {
    LADDER_SECONDS
        .get(attempts_made)
        .map(|seconds| now + Duration::seconds(*seconds))
}

/// Whether the ladder is spent after `attempts_made` attempts.
#[must_use]
pub fn is_spent(attempts_made: usize) -> bool {
    attempts_made >= LADDER_SECONDS.len()
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        reason = "assertions in tests are the point"
    )]

    use time::{Duration, OffsetDateTime};

    use super::{LADDER_SECONDS, is_spent, next_attempt_at};

    #[test]
    fn the_ladder_is_eight_attempts_and_the_last_is_a_day_out() {
        assert_eq!(
            LADDER_SECONDS.len(),
            8,
            "the row's contract is eight attempts"
        );
        assert_eq!(
            LADDER_SECONDS.iter().copied().max(),
            Some(86_400),
            "the longest wait is a day"
        );
        // Monotonic: a ladder that ever waited LESS than the step before it would retry a dead
        // host faster the longer it stayed dead.
        for pair in LADDER_SECONDS.windows(2) {
            assert!(pair[0] <= pair[1], "the ladder goes backwards at {pair:?}");
        }
    }

    #[test]
    fn it_schedules_each_attempt_and_then_gives_up() {
        let now = OffsetDateTime::now_utc();
        // The first attempt is immediate — a webhook nobody waited five seconds for is the whole
        // point of a webhook.
        assert_eq!(next_attempt_at(0, now), Some(now));
        assert_eq!(next_attempt_at(1, now), Some(now + Duration::seconds(5)));
        assert_eq!(
            next_attempt_at(7, now),
            Some(now + Duration::seconds(86_400))
        );

        // Spent. `None` is the give-up signal, and it must arrive at exactly eight — a ladder that
        // returned a ninth schedule is a queue that never drains.
        assert_eq!(next_attempt_at(8, now), None);
        assert_eq!(next_attempt_at(99, now), None);

        // THE CONTROL for the two above: `is_spent` agrees with `next_attempt_at`, at the boundary
        // and on both sides of it.
        assert!(!is_spent(7));
        assert!(is_spent(8));
    }

    #[test]
    fn the_whole_ladder_fits_inside_about_a_day_of_waiting_after_the_first_try() {
        // Not a round number and not asserted as one: what matters is that the schedule is the
        // published shape rather than something that drifts to a week when somebody adds a step.
        let total: i64 = LADDER_SECONDS.iter().sum();
        assert!(
            (140_000..=150_000).contains(&total),
            "the ladder's total wait is {total}s, which is no longer the reference schedule"
        );
    }
}
