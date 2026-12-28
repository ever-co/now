// SPDX-License-Identifier: Apache-2.0
//! `ever-now-admin staging …`, the binary itself (spec 034 FR-012a, spec 045).
//!
//! What the acts do is held against the fake rail in `crates/api/tests/staging.rs`. What is held
//! here is the command line an operator, and a script, actually meets:
//!
//! - a minted token is the ONE line on stdout, and everything a person reads is on stderr — so a
//!   capture holds the secret and nothing else;
//! - a refusal exits 2 with nothing on stdout: the wrong database, a process that holds a live
//!   payment key (named by its variable, never by its value), a workspace that is not there, and
//!   a take-over in a process with no payment rail.
//!
//! These require Postgres and skip without `DATABASE_URL`, like every integration test here.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::too_many_lines,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use ever_now_db::{PgPool, apply as apply_migrations, connect};
use sqlx::Acquire as _;
use time::OffsetDateTime;

fn database_url() -> Option<String> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the production \
             refusal of a staff act is a safety property and must not be skipped silently"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    Some(url)
}

async fn pool(url: &str) -> PgPool {
    let pool = connect(url, 4).await.expect("unreachable database");
    for set in ever_now_api::plugins::migration_sets() {
        apply_migrations(&pool, &set).await.expect("migrations");
    }
    pool
}

fn unique(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() % 1_000_000_000)
        .unwrap_or_default();
    format!("{label}{nanos}x{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// A workspace staff provisioned for an owner who has signed in to nothing; its id.
async fn provisioned(pool: &PgPool) -> String {
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    let (owner, _) = ever_now_auth::find_or_create_account(
        &mut tx,
        &format!("{}@example.test", unique("stagingcli")),
    )
    .await
    .expect("an owner");
    let entity = ever_now_plugin_host::MoneyScope::launch_defaults().platform_entity;
    let made = ever_now_auth::workspace::provision_workspace(
        &mut tx,
        &owner,
        "A provisioned provider",
        entity.as_str(),
        now,
    )
    .await
    .expect("a provisioned workspace");
    tx.commit().await.expect("commit");
    made.id
}

/// Runs the binary with a clean slate of the variables that decide what it composes, plus `env`.
fn run(url: &str, args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ever-now-admin"));
    command.env("DATABASE_URL", url);
    for name in [
        "EVER_NOW_RAIL",
        "EVER_NOW_DEMO_MODE",
        "STRIPE_SECRET_KEY",
        "STRIPE_PUBLISHABLE_KEY",
        "EVER_PAY_SECRET_KEY",
    ] {
        command.env_remove(name);
    }
    for (name, value) in env {
        command.env(name, value);
    }
    command.args(args).output().expect("the command runs")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

async fn rows(pool: &PgPool, workspace_id: &str) -> (i64, i64, bool) {
    let credentials: i64 = sqlx::query_scalar(
        "SELECT count(*)::BIGINT FROM workspace_credential WHERE workspace_id = $1",
    )
    .bind(workspace_id)
    .fetch_one(pool)
    .await
    .expect("credentials");
    let audit: i64 =
        sqlx::query_scalar("SELECT count(*)::BIGINT FROM workspace_audit WHERE workspace_id = $1")
            .bind(workspace_id)
            .fetch_one(pool)
            .await
            .expect("audit rows");
    let accepted: bool =
        sqlx::query_scalar("SELECT tos_accepted_at IS NOT NULL FROM workspace WHERE id = $1")
            .bind(workspace_id)
            .fetch_one(pool)
            .await
            .expect("the workspace");
    (credentials, audit, accepted)
}

#[tokio::test]
async fn a_minted_token_is_the_only_line_on_stdout_and_a_refusal_prints_none() {
    let Some(url) = database_url() else { return };
    let pool = pool(&url).await;
    let workspace_id = provisioned(&pool).await;
    let database: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .expect("current_database");
    let before = rows(&pool, &workspace_id).await;
    let mint = |confirm: &str, workspace: &str| {
        run(
            &url,
            &[
                "staging",
                "mint-credential",
                "--confirm-database",
                confirm,
                "--workspace",
                workspace,
                "--name",
                "ever-ops",
                "--scopes",
                "webhooks.write,events.read,payouts.read",
            ],
            &[],
        )
    };

    let refused = mint("ever_now_somewhere_else", &workspace_id);
    assert_eq!(refused.status.code(), Some(2), "{}", stderr(&refused));
    assert!(
        refused.stdout.is_empty(),
        "a refusal prints nothing on stdout"
    );
    assert!(
        stderr(&refused).contains("refusing to mint: you confirmed database"),
        "{}",
        stderr(&refused)
    );
    let nowhere = mint(&database, "01NOSUCHWORKSPACE");
    assert_eq!(nowhere.status.code(), Some(2), "{}", stderr(&nowhere));
    assert!(nowhere.stdout.is_empty());
    assert!(
        stderr(&nowhere).contains("no workspace"),
        "{}",
        stderr(&nowhere)
    );
    assert_eq!(rows(&pool, &workspace_id).await, before);

    let minted = mint(&database, &workspace_id);
    let said = stderr(&minted);
    assert!(minted.status.success(), "{said}");
    let stdout = String::from_utf8(minted.stdout).expect("utf-8");
    let token = stdout.trim_end();
    assert!(
        token.starts_with("ever_now_ws_") && !token.contains(char::is_whitespace),
        "stdout is the token and nothing else"
    );
    assert!(said.contains(&workspace_id), "{said}");
    assert!(
        said.contains("scopes: webhooks.write, events.read, payouts.read"),
        "{said}"
    );
    assert!(!said.contains(token), "the token is not repeated on stderr");
    let after = rows(&pool, &workspace_id).await;
    assert_eq!(
        (after.0, after.1, after.2),
        (before.0 + 1, before.1 + 1, false),
        "one credential, one audit row, and the terms still the owner's to accept"
    );

    // A second run under the same name is refused, and says how to go on.
    let twice = mint(&database, &workspace_id);
    assert_eq!(twice.status.code(), Some(2), "{}", stderr(&twice));
    assert!(twice.stdout.is_empty());
    assert!(stderr(&twice).contains("--rotate"), "{}", stderr(&twice));
}

#[tokio::test]
async fn a_take_over_the_command_refuses_exits_2_and_writes_nothing() {
    let Some(url) = database_url() else { return };
    let pool = pool(&url).await;
    let workspace_id = provisioned(&pool).await;
    let database: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .expect("current_database");
    let before = rows(&pool, &workspace_id).await;
    let take_over = |confirm: &str, workspace: &str, env: &[(&str, &str)]| {
        run(
            &url,
            &[
                "staging",
                "take-over",
                "--confirm-database",
                confirm,
                "--workspace",
                workspace,
            ],
            env,
        )
    };
    let refused = |output: &Output, sentence: &str| {
        let said = stderr(output);
        assert_eq!(output.status.code(), Some(2), "{said}");
        assert!(
            output.stdout.is_empty(),
            "a refusal prints nothing on stdout"
        );
        assert!(
            said.contains("refused, nothing written to the database: ") && said.contains(sentence),
            "{said}"
        );
    };

    // The wrong database.
    refused(
        &take_over("ever_now_somewhere_else", &workspace_id, &[]),
        "refusing to take over: you confirmed database `ever_now_somewhere_else`",
    );
    // A live payment key in the process: named by its variable, and its value is printed nowhere.
    let live = take_over(
        &database,
        &workspace_id,
        &[("STRIPE_SECRET_KEY", "sk_live_DO_NOT_PRINT")],
    );
    refused(&live, "holds a live payment key (`STRIPE_SECRET_KEY`)");
    assert!(!stderr(&live).contains("DO_NOT_PRINT"));
    // A workspace that is not there.
    refused(
        &take_over(&database, "no-such-provider", &[]),
        "no workspace",
    );
    // No payment rail in this process: nothing to onboard a payee on, and so nothing accepted.
    refused(
        &take_over(&database, &workspace_id, &[]),
        "this process has no payment rail",
    );
    assert_eq!(
        rows(&pool, &workspace_id).await,
        before,
        "no refusal wrote anything"
    );

    // A dry run with a rail: it says what it would do and what the rail answered, and writes
    // nothing.
    let dry = run(
        &url,
        &[
            "staging",
            "take-over",
            "--confirm-database",
            &database,
            "--workspace",
            &workspace_id,
            "--dry-run",
        ],
        &[("EVER_NOW_RAIL", "fake"), ("EVER_NOW_DEMO_MODE", "1")],
    );
    let described = String::from_utf8_lossy(&dry.stdout).into_owned();
    assert!(dry.status.success(), "{}{described}", stderr(&dry));
    assert!(described.contains("DRY RUN"), "{described}");
    assert!(
        described.contains("TEST key. Can it onboard a payee: yes"),
        "{described}"
    );
    assert!(
        described.contains("seller terms: would be accepted"),
        "{described}"
    );
    assert_eq!(
        rows(&pool, &workspace_id).await,
        before,
        "a dry run wrote nothing"
    );

    // The control: with the demo rail composed, the same command takes the workspace over. The
    // fake rail lives in the process, so what outlives it is what the command wrote itself: the
    // acceptance and its audit rows.
    let done = take_over(
        &database,
        &workspace_id,
        &[("EVER_NOW_RAIL", "fake"), ("EVER_NOW_DEMO_MODE", "1")],
    );
    let printed = String::from_utf8_lossy(&done.stdout).into_owned();
    assert!(done.status.success(), "{}{printed}", stderr(&done));
    assert!(printed.contains(&workspace_id), "{printed}");
    assert!(
        printed.contains("seller terms: accepted for the owner, by staff"),
        "{printed}"
    );
    assert!(printed.contains("CANNOT RECEIVE YET"), "{printed}");
    assert!(!printed.contains('@'), "no address is printed: {printed}");
    let after = rows(&pool, &workspace_id).await;
    assert!(after.2, "the acceptance is on record");
    assert_eq!(after.1, before.1 + 2, "member.accept and payee.onboard");
}
