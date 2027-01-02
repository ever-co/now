// SPDX-License-Identifier: Apache-2.0
//! Spec 040 phase A on real Postgres: one trial per company per seller (A4, A9), the free mail
//! override (A5), the deadlines (US2.2, US2.3), and what each transition publishes (FR-010).

#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::unwrap_used,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use ever_now_core::{Currency, Money};
use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_api::{Effect, Effects, MigrationSet};
use ever_now_plugin_trials::{
    APPLICATIONS_PER_DAY, Answers, Application, DecidedBy, EXPIRE_JOB, Expiry, Grant, MIGRATIONS,
    NewApplication, Recorded, Refusal, Seller, Start, Status, TRIAL_APPLIED, TRIAL_APPROVED,
    TRIAL_DECLINED, TRIAL_EXPIRED, TrialPolicy, apply, approve, decline, expire_due, lock,
    refuse_approval, store,
};
use sqlx::{Acquire as _, PgConnection, PgPool};
use time::{Duration, OffsetDateTime};
use ulid::Ulid;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 6).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    apply_migrations(
        &pool,
        &MigrationSet {
            schema: "p_trials",
            migrations: MIGRATIONS,
        },
    )
    .await
    .expect("trials migrations");
    Some(pool)
}

fn unique(label: &str) -> String {
    format!("{label}-{}", Ulid::new().to_string().to_ascii_lowercase())
}

/// A company nobody else in this database has.
fn company() -> String {
    format!("{}.example", unique("acme"))
}

fn seller() -> Seller {
    Seller {
        handle: unique("seller"),
        workspace_id: None,
    }
}

fn application(seller: &Seller, email: &str) -> NewApplication {
    NewApplication {
        seller: seller.clone(),
        buyer_account: unique("buyer"),
        work_email: email.to_owned(),
        answers: Answers {
            company: Some("Acme".to_owned()),
            repo_urls: vec!["https://code.example.test/app".to_owned()],
            tools: vec!["rust".to_owned()],
            what_they_want_to_do: "Port our billing worker.".to_owned(),
            ..Answers::default()
        },
        hours: 4,
        proposed_start: None,
    }
}

async fn applied(conn: &mut PgConnection, new: &NewApplication) -> Recorded {
    apply(
        conn,
        new,
        &TrialPolicy::defaults(),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("storage")
    .expect("accepted")
}

/// The whole approval the composition root runs, in one transaction.
async fn approval(
    pool: &PgPool,
    id: &str,
    seller: &Seller,
    override_free_mail: bool,
) -> Result<Recorded, Refusal> {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let now = OffsetDateTime::now_utc();
    let row = lock(&mut tx, id).await.expect("lock").expect("exists");
    if let Some(refusal) = refuse_approval(&mut tx, &row, seller, override_free_mail)
        .await
        .expect("check")
    {
        return Err(refusal);
    }
    let recorded = approve(
        &mut tx,
        &row,
        seller,
        Grant {
            start: Start::Queue { at: now },
            over_time: false,
        },
        DecidedBy::Console,
        &TrialPolicy::defaults(),
        now,
    )
    .await
    .expect("approve");
    tx.commit().await.expect("commit");
    Ok(recorded)
}

/// The types of the events in `effects`, and the kinds of the jobs.
fn published(effects: &Effects) -> (Vec<String>, Vec<String>) {
    let mut events = Vec::new();
    let mut jobs = Vec::new();
    for effect in effects.as_slice() {
        match effect {
            Effect::Event(event) => events.push(event.event_type.clone()),
            Effect::Job(job) => jobs.push(job.kind.clone()),
            other => panic!("an application proposes only events and jobs, not {other:?}"),
        }
    }
    (events, jobs)
}

async fn run_out(pool: &PgPool, application: &Application, column: &str) {
    let at = OffsetDateTime::now_utc() - Duration::minutes(1);
    let sql = match column {
        "decide_by" => "UPDATE p_trials.application SET decide_by = $2 WHERE id = $1",
        "pay_by" => "UPDATE p_trials.application SET pay_by = $2 WHERE id = $1",
        other => panic!("no deadline called {other}"),
    };
    sqlx::query(sql)
        .bind(&application.id)
        .bind(at)
        .execute(pool)
        .await
        .expect("move the deadline");
}

#[tokio::test]
async fn an_application_is_recorded_once_and_schedules_its_own_deadline() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let seller = seller();
    let domain = company();
    let new = application(&seller, &format!("ana@{domain}"));

    let first = applied(&mut conn, &new).await;
    assert_eq!(first.application.status, Status::Applied);
    assert_eq!(first.application.company_key, domain);
    assert!(!first.application.free_mail);
    assert_eq!(
        published(&first.effects),
        (vec![TRIAL_APPLIED.to_owned()], vec![EXPIRE_JOB.to_owned()])
    );

    // The browser lost the answer and sent it again: the same application, and nothing published.
    let again = applied(&mut conn, &new).await;
    assert_eq!(again.application.id, first.application.id);
    assert_eq!(published(&again.effects), (vec![], vec![]));

    // Other answers while the first is open are refused, not silently dropped.
    let mut changed = new.clone();
    changed.answers.what_they_want_to_do = "Something else.".to_owned();
    let refused = apply(
        &mut conn,
        &changed,
        &TrialPolicy::defaults(),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("storage")
    .expect_err("one open application per seller");
    assert_eq!(
        refused,
        Refusal::AlreadyApplied {
            application_id: first.application.id.clone()
        }
    );

    // The control: the same person may ask somebody else.
    let mut elsewhere = new;
    elsewhere.seller = self::seller();
    applied(&mut conn, &elsewhere).await;
}

#[tokio::test]
async fn a_company_has_one_trial_with_a_seller_and_may_have_another_with_the_next() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let domain = company();
    // Two accounts of one workspace are one provider.
    let workspace = unique("workspace");
    let lead = Seller {
        handle: unique("lead"),
        workspace_id: Some(workspace.clone()),
    };
    let helper = Seller {
        handle: unique("helper"),
        workspace_id: Some(workspace),
    };
    let ana = applied(&mut conn, &application(&lead, &format!("ana@{domain}"))).await;
    // Bo applies before Ana is approved: both may wait, one may be approved.
    let bo = applied(&mut conn, &application(&helper, &format!("bo@{domain}"))).await;

    approval(&pool, &ana.application.id, &lead, false)
        .await
        .expect("the first approval");
    let second = approval(&pool, &bo.application.id, &helper, false)
        .await
        .expect_err("one per company");
    let refused = Refusal::CompanyHasTrial {
        company_key: domain.clone(),
    };
    assert_eq!(second, refused);
    assert!(second.sentence().contains(&domain));

    // And a third person is refused before the seller is asked at all.
    let cy = apply(
        &mut conn,
        &application(&lead, &format!("cy@eng.{domain}")),
        &TrialPolicy::defaults(),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("storage")
    .expect_err("one per company");
    assert_eq!(cy, refused);

    // The control: another seller is another provider.
    let other = seller();
    let elsewhere = applied(&mut conn, &application(&other, &format!("cy@{domain}"))).await;
    approval(&pool, &elsewhere.application.id, &other, false)
        .await
        .expect("another seller");
}

/// A9: two approvals for one company at the same moment, over and over. Exactly one wins each time,
/// and two different companies both do.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_approvals_at_once_for_one_company_approve_one() {
    let Some(pool) = pool().await else { return };
    for _ in 0..100 {
        let mut conn = pool.acquire().await.expect("connection");
        let seller = seller();
        let domain = company();
        let ana = applied(&mut conn, &application(&seller, &format!("ana@{domain}"))).await;
        let bo = applied(&mut conn, &application(&seller, &format!("bo@{domain}"))).await;
        let other = applied(
            &mut conn,
            &application(&seller, &format!("cy@{}", company())),
        )
        .await;
        drop(conn);
        let (first, second, third) = tokio::join!(
            approval(&pool, &ana.application.id, &seller, false),
            approval(&pool, &bo.application.id, &seller, false),
            approval(&pool, &other.application.id, &seller, false),
        );
        assert!(
            first.is_ok() ^ second.is_ok(),
            "exactly one: {first:?} {second:?}"
        );
        let loser = first.err().or(second.err()).expect("one was refused");
        assert_eq!(
            loser,
            Refusal::CompanyHasTrial {
                company_key: domain
            }
        );
        third.expect("another company is not in the way");
    }
}

#[tokio::test]
async fn a_free_mail_address_needs_the_seller_to_say_so() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let seller = seller();
    let email = format!("{}@gmail.com", unique("ana"));
    let free = applied(&mut conn, &application(&seller, &email)).await;
    assert!(free.application.free_mail);
    assert_eq!(free.application.company_key, email);

    let refused = approval(&pool, &free.application.id, &seller, false)
        .await
        .expect_err("asked first");
    assert_eq!(refused, Refusal::FreeMail);
    approval(&pool, &free.application.id, &seller, true)
        .await
        .expect("said so");

    // Another person at the same provider is another company.
    let next = applied(
        &mut conn,
        &application(&seller, &format!("{}@gmail.com", unique("bo"))),
    )
    .await;
    approval(&pool, &next.application.id, &seller, true)
        .await
        .expect("another address");
}

#[tokio::test]
async fn an_approval_freezes_the_fee_and_gives_a_deadline() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let seller = seller();
    let new = application(&seller, &format!("ana@{}", company()));
    let open = applied(&mut conn, &new).await.application;
    assert_eq!(open.fee, None);

    let recorded = approval(&pool, &open.id, &seller, false)
        .await
        .expect("approved");
    let approved = &recorded.application;
    assert_eq!(approved.status, Status::Approved);
    assert_eq!(approved.fee, Some(Money::from_minor(900, Currency::Usd)));
    assert_eq!(approved.start_basis.as_deref(), Some("queue"));
    assert_eq!(
        approved.pay_by.expect("a deadline") - approved.decided_at.expect("decided"),
        Duration::hours(48)
    );
    assert_eq!(
        published(&recorded.effects),
        (vec![TRIAL_APPROVED.to_owned()], vec![EXPIRE_JOB.to_owned()])
    );
    let event = recorded
        .effects
        .as_slice()
        .iter()
        .find_map(|effect| match effect {
            Effect::Event(event) => Some(event),
            _ => None,
        })
        .expect("the event");
    assert_eq!(event.topic, format!("seller/{}", seller.handle));
    assert_eq!(event.data["fee"]["amount_minor"], 900);
    assert_eq!(event.data["decided_by"], "console");

    // Decided once: neither a second approval nor a decline finds anything to do.
    let refused = Refusal::AlreadyDecided {
        status: Status::Approved,
    };
    assert_eq!(
        approval(&pool, &open.id, &seller, false)
            .await
            .expect_err("decided"),
        refused
    );
    let late = decline(
        &mut conn,
        approved,
        None,
        DecidedBy::Console,
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("storage")
    .expect_err("decided");
    assert_eq!(late, refused);
}

#[tokio::test]
async fn a_decline_keeps_the_reason_and_lets_the_company_ask_again() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let seller = seller();
    let new = application(&seller, &format!("ana@{}", company()));
    let open = applied(&mut conn, &new).await.application;
    let declined = decline(
        &mut conn,
        &open,
        Some("  We are fully booked this month. "),
        DecidedBy::WorkspaceApi,
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("storage")
    .expect("declined");
    assert_eq!(declined.application.status, Status::Declined);
    assert_eq!(
        declined.application.decline_reason.as_deref(),
        Some("We are fully booked this month.")
    );
    assert_eq!(
        published(&declined.effects),
        (vec![TRIAL_DECLINED.to_owned()], vec![])
    );
    let again = applied(&mut conn, &new).await.application;
    assert_ne!(again.id, open.id);

    let long = "x".repeat(501);
    decline(
        &mut conn,
        &again,
        Some(&long),
        DecidedBy::Console,
        OffsetDateTime::now_utc(),
    )
    .await
    .expect_err("501 characters");
}

#[tokio::test]
async fn an_undecided_application_runs_out_at_its_deadline_and_not_before() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let seller = seller();
    let new = application(&seller, &format!("ana@{}", company()));
    let open = applied(&mut conn, &new).await.application;

    // The control: a job that comes early is put back to the deadline, and nothing moves.
    let early = expire_due(&mut conn, &open.id).await.expect("storage");
    assert!(
        matches!(early, Expiry::Later(at) if at == open.decide_by),
        "{early:?}"
    );

    run_out(&pool, &open, "decide_by").await;
    let Expiry::Due(expired) = expire_due(&mut conn, &open.id).await.expect("storage") else {
        panic!("the deadline has passed");
    };
    assert_eq!(expired.application.status, Status::Expired);
    assert_eq!(
        published(&expired.effects),
        (vec![TRIAL_EXPIRED.to_owned()], vec![])
    );
    // Once: the job run again does nothing, and the seller cannot decide it any more.
    assert!(matches!(
        expire_due(&mut conn, &open.id).await.expect("storage"),
        Expiry::Never
    ));
    assert_eq!(
        approval(&pool, &open.id, &seller, false)
            .await
            .expect_err("expired"),
        Refusal::AlreadyDecided {
            status: Status::Expired
        }
    );
}

#[tokio::test]
async fn an_unpaid_approval_runs_out_and_gives_the_company_its_trial_back() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let seller = seller();
    let new = application(&seller, &format!("ana@{}", company()));
    let open = applied(&mut conn, &new).await.application;
    let approved = approval(&pool, &open.id, &seller, false)
        .await
        .expect("approved")
        .application;

    // The first deadline's job finds an approval that still has time, and waits for it.
    let early = expire_due(&mut conn, &open.id).await.expect("storage");
    assert!(
        matches!(early, Expiry::Later(at) if Some(at) == approved.pay_by),
        "{early:?}"
    );

    run_out(&pool, &open, "pay_by").await;
    assert!(matches!(
        expire_due(&mut conn, &open.id).await.expect("storage"),
        Expiry::Due(_)
    ));
    let again = applied(&mut conn, &new).await.application;
    approval(&pool, &again.id, &seller, false)
        .await
        .expect("nothing was paid, so the company still has its one trial");
}

#[tokio::test]
async fn one_account_cannot_fill_every_sellers_list() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let mut new = application(&seller(), &format!("ana@{}", company()));
    for _ in 0..APPLICATIONS_PER_DAY {
        new.seller = seller();
        applied(&mut conn, &new).await;
    }
    new.seller = seller();
    let refused = apply(
        &mut conn,
        &new,
        &TrialPolicy::defaults(),
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("storage")
    .expect_err("one more than a day allows");
    assert_eq!(refused, Refusal::TooMany);
    // A day later the count has moved on.
    apply(
        &mut conn,
        &new,
        &TrialPolicy::defaults(),
        OffsetDateTime::now_utc() + Duration::days(1) + Duration::minutes(1),
    )
    .await
    .expect("storage")
    .expect("tomorrow");
}

#[tokio::test]
async fn a_seller_reads_its_own_applications_newest_first() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let (mine, other) = (seller(), seller());
    let first = applied(
        &mut conn,
        &application(&mine, &format!("ana@{}", company())),
    )
    .await
    .application;
    let second = applied(&mut conn, &application(&mine, &format!("bo@{}", company())))
        .await
        .application;
    let theirs = applied(
        &mut conn,
        &application(&other, &format!("cy@{}", company())),
    )
    .await
    .application;

    let handles = vec![mine.handle.clone()];
    let ids = |rows: Vec<Application>| rows.into_iter().map(|row| row.id).collect::<Vec<_>>();
    let all = store::for_sellers(&mut conn, &handles, None, None, 10)
        .await
        .expect("storage");
    assert_eq!(ids(all), vec![second.id.clone(), first.id.clone()]);
    let next = store::for_sellers(&mut conn, &handles, None, Some(&second.id), 10)
        .await
        .expect("storage");
    assert_eq!(ids(next), vec![first.id.clone()]);
    approval(&pool, &first.id, &mine, false)
        .await
        .expect("approved");
    let waiting = store::for_sellers(&mut conn, &handles, Some(Status::Applied), None, 10)
        .await
        .expect("storage");
    assert_eq!(ids(waiting), vec![second.id]);

    let sent = store::for_applicant(&mut conn, &theirs.buyer_account, 10)
        .await
        .expect("storage");
    assert_eq!(ids(sent), vec![theirs.id]);
}
