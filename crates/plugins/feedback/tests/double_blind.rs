// SPDX-License-Identifier: Apache-2.0
//! The blind, against a real database (spec 008, ruling D5 with its D50 amendment).
//!
//! # Why these need Postgres and cannot be unit tests
//!
//! The reveal is enforced in SQL — `p_feedback.is_revealed`, inside the `WHERE` clause of the one
//! query that can reach the counterpart's row — precisely so that an unrevealed review is never
//! fetched and cannot leak through a later `Serialize` derive, a debug log or a new response
//! field. A test that checked the Rust copy of the rule would be checking the copy, not the
//! enforcement point. `the_rust_and_sql_reveal_rules_agree` is the one that keeps the two honest.
//!
//! # What each test is holding shut, in the order D5 argues them
//!
//! 1. **Only the two parties.** A review is worth reading because a real trade stands behind it.
//! 2. **Neither side visible before the reveal.** Feedback visible early is not feedback — the
//!    first mover's review becomes a threat and the second's becomes a reply, which is the exact
//!    failure D5 chose the double-blind model to remove.
//! 3. **The deadline reveals a lone review.** Otherwise a party can bury a bad review by never
//!    answering it, and silence becomes a veto.
//! 4. **One block, one pair.** D50: one purchased billing block earns exactly one review pair, and
//!    the PRIMARY KEY is what makes that a fact about the database rather than a promise in a
//!    handler.
//! 5. **A weightless pair still exists.** D57: a linked-account sale earns no public credit, and
//!    the seller is told why — but the review is still written, because the parties' own record of
//!    what happened is not the public aggregate.
//!
//! Every absence assertion carries its control in the same test, because "the counterpart's review
//! is not here" and "nothing is here" look identical to an assertion and very different to a
//! reader.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_feedback::{
    BlockFacts, FeedbackPolicy, MIGRATIONS, Submission, announce_due, pair_view, reviews_for,
    store, submit, summary_for,
};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use ulid::Ulid;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the double-blind is a \
             trust guarantee and must not be skipped silently"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    apply_migrations(
        &pool,
        &MigrationSet {
            schema: "p_feedback",
            migrations: MIGRATIONS,
        },
    )
    .await
    .expect("feedback migrations");
    Some(pool)
}

fn unique(label: &str) -> String {
    format!("{label}-{}", Ulid::new())
}

/// A block that ended an hour ago, with two distinct parties and full review weight.
fn block(ended_at: OffsetDateTime) -> BlockFacts {
    BlockFacts {
        block_id: unique("block"),
        seller: unique("seller"),
        buyer: unique("buyer"),
        tag: String::new(),
        ended_at,
        counts: true,
        no_weight_reason: None,
    }
}

fn review(author: &str, rating: i16, comment: &str) -> Submission {
    Submission {
        author: author.to_owned(),
        rating,
        comment: comment.to_owned(),
    }
}

/// Only the block's two parties may review it.
#[tokio::test]
async fn only_the_two_parties_may_review() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let now = OffsetDateTime::now_utc();
    let facts = block(now - Duration::hours(1));
    let policy = FeedbackPolicy::defaults();

    // The seller opens the pair, which is what fixes the parties in storage.
    submit(
        &mut conn,
        &facts,
        &review(&facts.seller, 5, "great"),
        now,
        &policy,
    )
    .await
    .expect("the seller is a party");

    // A stranger is refused against the STORED block, not against the facts they present — so a
    // caller who passes themselves off as a party in `facts` still cannot write.
    let impostor = unique("stranger");
    let lie = BlockFacts {
        seller: impostor.clone(),
        ..facts.clone()
    };
    let refused = submit(
        &mut conn,
        &lie,
        &review(&impostor, 1, "not mine"),
        now,
        &policy,
    )
    .await;
    assert!(
        refused.is_err(),
        "a stranger wrote a review by presenting themselves as the seller"
    );

    // The control: the real BUYER, on the same block, is accepted — so the refusal above is about
    // who the author is and not about the block having become unwritable.
    submit(
        &mut conn,
        &facts,
        &review(&facts.buyer, 4, "fine"),
        now,
        &policy,
    )
    .await
    .expect("the buyer is a party");
}

/// Neither side sees the other's review until both have submitted.
#[tokio::test]
async fn neither_side_is_visible_before_both_have_submitted() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let now = OffsetDateTime::now_utc();
    let facts = block(now - Duration::hours(1));
    let policy = FeedbackPolicy::defaults();

    submit(
        &mut conn,
        &facts,
        &review(&facts.seller, 5, "the seller's words"),
        now,
        &policy,
    )
    .await
    .expect("first submission");

    // The buyer looks before writing: they see that they are waited on, and nothing of the
    // seller's review.
    let view = pair_view(&mut conn, &facts.block_id, &facts.buyer, now)
        .await
        .expect("pair view")
        .expect("the buyer is a party");
    assert!(!view.revealed, "one submission does not reveal a pair");
    let serialised = serde_json::to_string(&view).expect("serialisable");
    assert!(
        !serialised.contains("the seller's words"),
        "the counterpart's text reached the buyer before the reveal: {serialised}"
    );

    // The public read is empty too — the blind is not a property of one endpoint.
    let public = reviews_for(&mut conn, &facts.buyer, now, 50)
        .await
        .expect("public reviews");
    assert!(
        public.is_empty(),
        "an unrevealed review is published about its subject"
    );

    // ── The control ──────────────────────────────────────────────────────────
    // The second submission reveals, and the same two reads now carry the same text. Without this
    // the two absences above would pass identically on a feature that never stores anything.
    submit(
        &mut conn,
        &facts,
        &review(&facts.buyer, 4, "the buyer's words"),
        now,
        &policy,
    )
    .await
    .expect("second submission");

    let view = pair_view(&mut conn, &facts.block_id, &facts.buyer, now)
        .await
        .expect("pair view")
        .expect("the buyer is a party");
    assert!(view.revealed, "both sides submitted; the pair must reveal");
    let serialised = serde_json::to_string(&view).expect("serialisable");
    assert!(
        serialised.contains("the seller's words"),
        "after the reveal the counterpart's review must be readable: {serialised}"
    );
    assert!(
        !reviews_for(&mut conn, &facts.buyer, now, 50)
            .await
            .expect("public reviews")
            .is_empty(),
        "a revealed review must be published about its subject"
    );
}

/// The deadline reveals a lone review, so silence cannot bury one.
#[tokio::test]
async fn the_deadline_reveals_a_review_the_other_side_never_answered() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let policy = FeedbackPolicy::defaults();
    // Ended long enough ago that the window has already closed at `now`.
    let ended = OffsetDateTime::now_utc() - policy.window - Duration::hours(1);
    let facts = block(ended);
    // Submitted while the window was still open — the review is legitimate, the answer never came.
    let wrote_at = ended + Duration::hours(1);

    submit(
        &mut conn,
        &facts,
        &review(&facts.buyer, 2, "did not show"),
        wrote_at,
        &policy,
    )
    .await
    .expect("the buyer reviewed inside the window");

    // Before the deadline: invisible, as the test above proves for the both-sides route.
    let early = reviews_for(&mut conn, &facts.seller, wrote_at, 50)
        .await
        .expect("public reviews");
    assert!(
        early.is_empty(),
        "a lone review is invisible inside the window"
    );

    // After it: visible, with no worker having run. Visibility is derived from the predicate, not
    // flipped by a job, so a stalled queue delays the announcement and never the reveal.
    let now = OffsetDateTime::now_utc();
    let late = reviews_for(&mut conn, &facts.seller, now, 50)
        .await
        .expect("public reviews");
    assert_eq!(
        late.len(),
        1,
        "the window closed; the unanswered review must be readable"
    );

    // And the announcement is a separate, at-most-once claim on telling people.
    let announced = announce_due(&mut conn, &facts.block_id)
        .await
        .expect("announce")
        .into_announced();
    assert!(
        announced.is_some(),
        "the first pass claims the announcement"
    );
    assert!(
        announce_due(&mut conn, &facts.block_id)
            .await
            .expect("announce")
            .into_announced()
            .is_none(),
        "a second pass must not announce the same pair twice"
    );
}

/// One purchased block earns exactly one review pair (D50), and a rewrite is refused.
#[tokio::test]
async fn one_block_earns_one_pair_and_an_edit_is_refused() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let now = OffsetDateTime::now_utc();
    let facts = block(now - Duration::hours(1));
    let policy = FeedbackPolicy::defaults();

    let first = review(&facts.seller, 5, "as written");
    submit(&mut conn, &facts, &first, now, &policy)
        .await
        .expect("first submission");

    // The IDENTICAL submission replays: a retried request must not be a second review, and must
    // not be an error either, or a network timeout becomes a reviewer's problem.
    submit(&mut conn, &facts, &first, now, &policy)
        .await
        .expect("an identical resubmission replays");

    // A DIFFERENT one is refused. A review that can be edited after the counterpart is revealed is
    // the blind defeated from the other direction.
    let edited = submit(
        &mut conn,
        &facts,
        &review(&facts.seller, 1, "changed my mind"),
        now,
        &policy,
    )
    .await;
    assert!(edited.is_err(), "a review was rewritten after submission");

    // Exactly one row stands for this side, and it is the original.
    let view = pair_view(&mut conn, &facts.block_id, &facts.seller, now)
        .await
        .expect("pair view")
        .expect("the seller is a party");
    let mine = serde_json::to_string(&view.yours).expect("serialisable");
    assert!(
        mine.contains("as written"),
        "the original review must stand: {mine}"
    );
    assert!(
        !mine.contains("changed my mind"),
        "the edit must not be stored: {mine}"
    );
}

/// A weightless pair is written and told about, and moves no public number (D5, D57).
///
/// The linkage VERDICT is not this plugin's to make — it is D10's, in `crates/plugins/risk`, which
/// is still a stub. What this test pins is the half that exists: given a verdict, feedback records
/// the review, carries the stated reason, and keeps the sale out of the public aggregate.
#[tokio::test]
async fn a_weightless_pair_is_recorded_with_its_reason_and_moves_no_public_number() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let now = OffsetDateTime::now_utc();
    let policy = FeedbackPolicy::defaults();

    let linked = BlockFacts {
        counts: false,
        no_weight_reason: Some("the buyer and the seller share a payment instrument".to_owned()),
        ..block(now - Duration::hours(1))
    };
    submit(
        &mut conn,
        &linked,
        &review(&linked.seller, 5, "excellent"),
        now,
        &policy,
    )
    .await
    .expect("the seller reviewed");
    submit(
        &mut conn,
        &linked,
        &review(&linked.buyer, 5, "excellent"),
        now,
        &policy,
    )
    .await
    .expect("the buyer reviewed");

    let summary = summary_for(&mut conn, &linked.seller, now)
        .await
        .expect("summary");
    assert_eq!(
        summary.count, 0,
        "a linked sale must move no public rating count"
    );

    // ── The control, and it is the whole test ────────────────────────────────
    // An UNLINKED pair, written the same way in the same transaction, DOES move the number. Without
    // it, `count == 0` would pass just as well on a summary that never counts anything.
    let honest = block(now - Duration::hours(1));
    submit(
        &mut conn,
        &honest,
        &review(&honest.seller, 5, "excellent"),
        now,
        &policy,
    )
    .await
    .expect("the seller reviewed");
    submit(
        &mut conn,
        &honest,
        &review(&honest.buyer, 5, "excellent"),
        now,
        &policy,
    )
    .await
    .expect("the buyer reviewed");
    let summary = summary_for(&mut conn, &honest.seller, now)
        .await
        .expect("summary");
    assert_eq!(
        summary.count, 1,
        "an ordinary sale must move the public rating count — otherwise the assertion above proves \
         nothing about linkage"
    );
}

/// The Rust copy of the reveal rule and the SQL one agree, on every case that matters.
///
/// The rule lives twice on purpose: Postgres enforces it where data leaves the database, and Rust
/// decides on a row already in hand whether submission is still open and an announcement is owed.
/// Two copies are only safe while something evaluates both on the same inputs, and this is it.
#[tokio::test]
async fn the_rust_and_sql_reveal_rules_agree() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let closes_at = OffsetDateTime::now_utc();
    // Both sides of every boundary: nobody / one side / both, before and after the deadline.
    for submitted in [0_i64, 1, 2, 3] {
        for offset in [-Duration::hours(1), Duration::ZERO, Duration::hours(1)] {
            let at = closes_at + offset;
            let sql = store::is_revealed_in_sql(&mut conn, submitted, closes_at, at)
                .await
                .expect("the SQL predicate");
            let rust = submitted >= 2 || at >= closes_at;
            assert_eq!(
                sql, rust,
                "the two copies of the reveal rule disagree at submitted={submitted}, \
                 offset={offset}"
            );
        }
    }
}

/// The deadline job decides "revealed" by the DATABASE's clock alone,
/// read after the block's lock — the clock the queue claims the job by. Round 2 took the later of
/// the caller's clock and the database's, which mended a worker running behind and let one running
/// ahead announce before the deadline. The deadline 20 seconds ahead by the database's clock: the
/// job is put back to the block's own close, exactly (any clock substituted that runs ahead of the
/// database's turns this red). Passed a second ago by the database's clock: announced exactly once.
#[tokio::test]
async fn a_deadline_is_judged_by_the_database_clock_alone() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let policy = FeedbackPolicy::defaults();
    let ended = OffsetDateTime::now_utc() - Duration::hours(1);
    let facts = block(ended);
    submit(
        &mut conn,
        &facts,
        &review(&facts.buyer, 4, "fine"),
        ended + Duration::minutes(5),
        &policy,
    )
    .await
    .expect("the buyer reviewed inside the window");

    // The window closes 20 seconds from now by the database's clock.
    let closes: OffsetDateTime = sqlx::query_scalar(
        "UPDATE p_feedback.block SET closes_at = now() + interval '20 seconds'
          WHERE block_id = $1 RETURNING closes_at",
    )
    .bind(&facts.block_id)
    .fetch_one(&pool)
    .await
    .expect("a deadline just ahead");
    let early = announce_due(&mut conn, &facts.block_id)
        .await
        .expect("announce");
    assert!(
        matches!(early, ever_now_plugin_feedback::Reveal::Later(at) if at == closes),
        "not yet revealed by the database's clock: put back to {closes}: {early:?}"
    );

    // The deadline passed a second ago by the database's clock.
    sqlx::query(
        "UPDATE p_feedback.block SET closes_at = now() - interval '1 second' WHERE block_id = $1",
    )
    .bind(&facts.block_id)
    .execute(&pool)
    .await
    .expect("close the window");
    assert!(
        announce_due(&mut conn, &facts.block_id)
            .await
            .expect("announce")
            .into_announced()
            .is_some(),
        "due by the database's clock"
    );
    assert!(
        matches!(
            announce_due(&mut conn, &facts.block_id)
                .await
                .expect("announce"),
            ever_now_plugin_feedback::Reveal::Never
        ),
        "announced exactly once"
    );
}
