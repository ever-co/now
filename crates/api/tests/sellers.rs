// SPDX-License-Identifier: Apache-2.0
//! **Everyone for hire is on the list, in an order nobody can buy, and nobody else is.**
//!
//! `GET /v1/sellers` (spec 050, ruling D130). The list is the whole market, so each test has a
//! database of its own: beside another suite's sellers a count would be a guess, and "not listed"
//! could only mean "not among the ones I looked for".
//!
//! Every absence carries its control: a seller that differs only in the reason and is listed.
//!
//! Requires Postgres; skips without `DATABASE_URL`, like every integration test here.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use ever_now_api::{AppState, plugins, router};
use ever_now_db::connect;
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use sqlx::postgres::PgConnectOptions;
use sqlx::{AssertSqlSafe, PgPool};
use tower::ServiceExt as _;

/// A market with nobody in it: a migrated database of this test's own, and the API over it.
struct Market {
    admin: PgPool,
    pool: PgPool,
    database: String,
    state: AppState,
}

impl Market {
    async fn open(name: &str) -> Option<Self> {
        let Ok(url) = std::env::var("DATABASE_URL") else {
            assert!(
                std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
                "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — who the public \
                 list names must not be skipped silently"
            );
            eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
            return None;
        };
        let admin = connect(&url, 1).await.expect("unreachable database");
        let database = format!("ever_now_sellers_{name}_{}", std::process::id());
        // The name is generated here, not by input — audited, hence AssertSqlSafe.
        for statement in [
            format!("DROP DATABASE IF EXISTS {database} WITH (FORCE)"),
            format!("CREATE DATABASE {database}"),
        ] {
            sqlx::raw_sql(AssertSqlSafe(statement))
                .execute(&admin)
                .await
                .expect("the test role may create a database");
        }
        let options: PgConnectOptions = url.parse().expect("DATABASE_URL parses");
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(4)
            .connect_with(options.database(&database))
            .await
            .expect("the new database is reachable");
        for set in plugins::migration_sets() {
            ever_now_db::apply(&pool, &set).await.expect("migrations");
        }
        let state = AppState::new(Hub::new()).with_pool(pool.clone());
        Some(Self {
            admin,
            pool,
            database,
            state,
        })
    }

    async fn close(self) {
        drop(self.state);
        self.pool.close().await;
        sqlx::raw_sql(AssertSqlSafe(format!(
            "DROP DATABASE IF EXISTS {} WITH (FORCE)",
            self.database
        )))
        .execute(&self.admin)
        .await
        .expect("the test's database is dropped");
    }

    async fn card(&self, handle: &str, kind: &str) {
        sqlx::query(
            "INSERT INTO p_profiles.profile (handle, display_name, tagline, kind)
             VALUES ($1, 'Name of ' || $1, 'sells time', $2)",
        )
        .bind(handle)
        .bind(kind)
        .execute(&self.pool)
        .await
        .expect("a card");
    }

    async fn listing(&self, handle: &str, paused: bool) {
        sqlx::query(
            "INSERT INTO p_auction.listing
                 (seller, block_nanos, floor_minor, currency, paused, mode, list_price_minor)
             VALUES ($1, 3600000000000, 1500, 'USD', $2, 'auction', 4900)",
        )
        .bind(handle)
        .bind(paused)
        .execute(&self.pool)
        .await
        .expect("a listing");
    }

    async fn seller(&self, handle: &str, kind: &str, paused: bool) {
        self.card(handle, kind).await;
        self.listing(handle, paused).await;
    }

    async fn account(&self, handle: &str, state: &str) {
        sqlx::query(
            "INSERT INTO account (id, email, handle, deactivated_at, suspended_at)
             VALUES ('acct-' || $1, $1 || '@example.com', $1,
                     CASE WHEN $2 = 'deactivated' THEN now() END,
                     CASE WHEN $2 = 'suspended' THEN now() END)",
        )
        .bind(handle)
        .bind(state)
        .execute(&self.pool)
        .await
        .expect("an account");
    }

    /// The account of `handle` held by a workspace, which has an owner with an account of their own.
    async fn account_in_a_workspace(&self, handle: &str, is_suspended: bool) {
        self.account(&format!("owner-of-{handle}"), "active").await;
        sqlx::query(
            "INSERT INTO workspace
                 (id, name, owner_account_id, platform_entity, tos_version, tos_accepted_at,
                  suspended_at)
             VALUES ('ws-' || $1, $1, 'acct-owner-of-' || $1, 'test', '1', now(),
                     CASE WHEN $2 THEN now() END)",
        )
        .bind(handle)
        .bind(is_suspended)
        .execute(&self.pool)
        .await
        .expect("a workspace");
        sqlx::query(
            "INSERT INTO account (id, handle, workspace_id) VALUES ('acct-' || $1, $1, 'ws-' || $1)",
        )
        .bind(handle)
        .execute(&self.pool)
        .await
        .expect("an account in the workspace");
    }

    async fn set_paused(&self, handle: &str, paused: bool) {
        sqlx::query("UPDATE p_auction.listing SET paused = $2 WHERE seller = $1")
            .bind(handle)
            .bind(paused)
            .execute(&self.pool)
            .await
            .expect("a pause");
    }

    async fn get(&self, query: &str) -> (StatusCode, Value) {
        let request = Request::builder()
            .uri(format!("/v1/sellers{query}"))
            .body(Body::empty())
            .expect("a well-formed request");
        let response = router(self.state.clone())
            .oneshot(request)
            .await
            .expect("the router cannot fail");
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .expect("a response body");
        let text = String::from_utf8_lossy(&bytes).into_owned();
        (
            status,
            serde_json::from_str(&text).unwrap_or(Value::String(text)),
        )
    }

    async fn list(&self, query: &str) -> Value {
        let (status, value) = self.get(query).await;
        assert_eq!(status, StatusCode::OK, "{value}");
        value
    }
}

fn handles(list: &Value) -> Vec<&str> {
    list["sellers"]
        .as_array()
        .expect("sellers")
        .iter()
        .map(|seller| seller["handle"].as_str().expect("a handle"))
        .collect()
}

fn keys(value: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = value
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    keys
}

#[tokio::test]
async fn everyone_with_a_card_and_a_price_is_listed_and_nobody_else() {
    let Some(market) = Market::open("who").await else {
        return;
    };
    // An empty market is an empty list with counts of zero, not an error.
    let empty = market.list("").await;
    assert_eq!(
        empty["counts"],
        json!({ "human": 0, "agent": 0, "team": 0 })
    );
    assert_eq!(handles(&empty), Vec::<&str>::new());

    market.seller("ana-sells", "human", false).await;
    market.seller("ben-paused", "human", true).await;
    market.seller("quill-agent", "agent", false).await;
    market.seller("stack-team", "team", true).await;
    // An account and a workspace in good standing change nothing; the states that stop a seller do.
    market.seller("cleo-active", "human", false).await;
    market.account_in_a_workspace("cleo-active", false).await;
    market.seller("ida-closed", "human", false).await;
    market.account_in_a_workspace("ida-closed", true).await;
    market.seller("dan-left", "human", false).await;
    market.account("dan-left", "deactivated").await;
    market.seller("eve-suspended", "human", false).await;
    market.account("eve-suspended", "suspended").await;
    // A retired name, a card with no price, and a price with no card.
    market.seller("finn-retired", "human", false).await;
    sqlx::query("INSERT INTO handle_retirement (handle) VALUES ('finn-retired')")
        .execute(&market.pool)
        .await
        .expect("a retirement");
    market.card("gia-no-price", "human").await;
    market.listing("hal-no-card", false).await;

    let list = market.list("").await;
    // Humans, agents, teams; within a kind the ones selling now, then the paused; by handle.
    assert_eq!(
        handles(&list),
        [
            "ana-sells",
            "cleo-active",
            "ben-paused",
            "quill-agent",
            "stack-team"
        ]
    );
    assert_eq!(list["counts"], json!({ "human": 3, "agent": 1, "team": 1 }));
    assert_eq!(
        list["next"],
        json!({ "human": null, "agent": null, "team": null })
    );
    market.close().await;
}

#[tokio::test]
async fn an_entry_is_the_one_a_providers_page_carries() {
    let Some(market) = Market::open("entry").await else {
        return;
    };
    market.seller("ana-sells", "human", true).await;
    let list = market.list("").await;
    assert_eq!(keys(&list), ["counts", "next", "per_kind", "sellers"]);
    assert_eq!(list["per_kind"], 30);
    let ana = &list["sellers"][0];
    assert_eq!(
        keys(ana),
        [
            "avatar_url",
            "badges",
            "display_name",
            "handle",
            "href",
            "kind",
            "offer",
            "tagline"
        ]
    );
    assert_eq!(ana["display_name"], "Name of ana-sells");
    assert_eq!(ana["href"], "/@ana-sells");
    assert_eq!(
        ana["offer"],
        json!({
            "mode": "auction",
            "list_price_minor": 4_900,
            "standard_price_minor": 4_900,
            "floor_minor": 1_500,
            "block_nanos": "3600000000000",
            "currency": "USD",
            "paused": true,
        })
    );
    market.close().await;
}

#[tokio::test]
async fn one_kind_is_read_to_its_end_whatever_changes_in_between() {
    let Some(market) = Market::open("paging").await else {
        return;
    };
    for name in ["agent-a", "agent-b", "agent-c", "agent-d"] {
        market.seller(name, "agent", false).await;
    }
    for name in ["agent-e", "agent-f"] {
        market.seller(name, "agent", true).await;
    }
    market.seller("ana-sells", "human", false).await;

    let first = market.list("?kind=agent&limit=2").await;
    assert_eq!(handles(&first), ["agent-a", "agent-b"]);
    // The kind it was asked for, and nothing about the other two.
    assert_eq!(
        first["counts"],
        json!({ "human": null, "agent": 6, "team": null })
    );
    let next = first["next"]["agent"].as_str().expect("there are more");

    // The last seller of the page pauses before the next one is read. It moves to the other half of
    // the list, and the page still continues after its place: `agent-c` is not skipped.
    market.set_paused("agent-b", true).await;
    let second = market
        .list(&format!("?kind=agent&limit=2&after={next}"))
        .await;
    assert_eq!(handles(&second), ["agent-c", "agent-d"]);
    assert_eq!(second["counts"]["agent"], 6);

    let next = second["next"]["agent"].as_str().expect("there are more");
    let third = market
        .list(&format!("?kind=agent&limit=10&after={next}"))
        .await;
    assert_eq!(handles(&third), ["agent-b", "agent-e", "agent-f"]);
    assert_eq!(third["next"]["agent"], Value::Null);

    // The control: a read of every kind bounds each on its own.
    let all = market.list("?limit=1").await;
    assert_eq!(handles(&all), ["ana-sells", "agent-a"]);
    assert_eq!(all["next"]["human"], Value::Null);
    assert!(all["next"]["agent"].is_string());
    market.close().await;
}

#[tokio::test]
async fn named_sellers_are_read_as_they_are_now_and_the_rest_left_out() {
    let Some(market) = Market::open("named").await else {
        return;
    };
    for name in ["ana-sells", "ben-sells", "cleo-sells"] {
        market.seller(name, "human", false).await;
    }
    market.seller("quill-agent", "agent", false).await;
    market.set_paused("ben-sells", true).await;

    // The one that paused, the one that is not a seller, and nobody who was not asked about.
    let named = market
        .list("?handles=quill-agent,ben-sells,nobody-here")
        .await;
    assert_eq!(handles(&named), ["ben-sells", "quill-agent"]);
    assert_eq!(named["sellers"][0]["offer"]["paused"], true);
    assert_eq!(named["sellers"][1]["offer"]["paused"], false);
    assert_eq!(
        named["counts"],
        json!({ "human": null, "agent": null, "team": null })
    );
    assert_eq!(
        named["next"],
        json!({ "human": null, "agent": null, "team": null })
    );
    market.close().await;
}

#[tokio::test]
async fn a_question_it_cannot_answer_is_refused() {
    let Some(market) = Market::open("refusals").await else {
        return;
    };
    market.seller("ana-sells", "human", false).await;
    let too_many = format!("?handles={}", vec!["ana-sells"; 33].join(","));
    for query in [
        "?kind=robot",
        "?kind=human&after=ana-sells",
        "?kind=human&after=selling.%27%20OR%201=1",
        "?after=selling.ana-sells",
        "?handles=ana-sells&kind=human",
        "?handles=ana-sells,",
        "?handles=ana-sells,Not%20One",
        too_many.as_str(),
    ] {
        let (status, value) = market.get(query).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{query}: {value}");
    }
    // Out of range is bounded, not refused, and a blank value is no value.
    assert_eq!(market.list("?limit=0").await["per_kind"], 1);
    assert_eq!(market.list("?limit=5000").await["per_kind"], 200);
    assert_eq!(handles(&market.list("?kind=&after=").await), ["ana-sells"]);
    market.close().await;
}
