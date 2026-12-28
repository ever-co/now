// SPDX-License-Identifier: Apache-2.0
//! `/out/{id}` end to end through the assembled router (ruling 7a): the click is
//! recorded once per visitor, exposed to the owner alone, and never recorded for a held link.
//!
//! # Why through the router and not the store
//!
//! `crates/plugins/profiles/tests/profiles.rs` proves the ledger's rules against `store::click`
//! directly. What only the router can prove is the part BETWEEN the request and the store: that
//! the visitor key is built from the headers a real request carries (so two requests from one
//! browser dedupe and two browsers do not), that the redirect answers with the headers the spec
//! names, and that the count reaches the owner's reads and none of the public ones. A dedupe that
//! works in the store and is fed a fresh key per request would count every request, and every
//! store test would stay green.
//!
//! Every "does not count" here is paired with a "does count" against the same route, for the usual
//! reason: a counter that never moves passes every absence assertion.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::atomic::{AtomicU64, Ordering};

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use ever_now_api::{AppState, plugins, router};
use ever_now_auth::{claim_handle, create_session, issue_login, verify_login};
use ever_now_db::{PgPool, apply as apply_migrations, connect};
use ever_now_moderation_api::{Category, Verdict, fake::FixedScreen};
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use sqlx::Acquire as _;
use time::OffsetDateTime;
use tower::ServiceExt as _;

/// A pool for ONE test, never shared: every `#[tokio::test]` builds its own runtime, and a pool
/// hoisted into a static outlives the first test's runtime.
async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the click-through is a \
             public surface"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    for set in plugins::migration_sets() {
        apply_migrations(&pool, &set).await.expect("migrations");
    }
    Some(pool)
}

/// The state a deployment has, with a screen that answers `verdict` for everything.
async fn state_with(verdict: Verdict) -> Option<(AppState, PgPool)> {
    let pool = pool().await?;
    let state = AppState::new(Hub::new())
        .with_pool(pool.clone())
        .with_screen(
            Some(std::sync::Arc::new(FixedScreen::new(verdict))),
            Some("test".to_owned()),
        );
    Some((state, pool))
}

/// A name no other test — or parallel thread — shares, short enough to claim (≤30).
fn unique(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() % 1_000_000_000)
        .unwrap_or_default();
    format!("{label}-{nanos}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// An account with a claimed handle and a live session: `(handle, session token)`.
async fn seller(pool: &PgPool, label: &str) -> (String, String) {
    let now = OffsetDateTime::now_utc();
    let handle = unique(label);
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let issued = issue_login(
        &mut tx,
        &format!("{handle}@example.test"),
        "http://admin.test/login/verify",
        now,
    )
    .await
    .expect("issue");
    let account = verify_login(&mut tx, &issued.raw, now)
        .await
        .expect("verify");
    claim_handle(&mut tx, &account.id, &handle)
        .await
        .expect("claim");
    let session = create_session(&mut tx, &account.id, now)
        .await
        .expect("session");
    tx.commit().await.expect("commit");
    (handle, session.raw)
}

async fn send(
    state: &AppState,
    request: Request<Body>,
) -> (StatusCode, Value, axum::http::HeaderMap) {
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("the router answers");
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("a body");
    let value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&bytes) }));
    (status, value, headers)
}

fn put_profile(token: &str, links: &Value) -> Request<Body> {
    Request::builder()
        .method("PUT")
        .uri("/v1/my/profile")
        .header("x-ever-now-session", token)
        .header("content-type", "application/json")
        .body(Body::from(
            json!({ "display_name": "Click Counter", "kind": "human", "links": links }).to_string(),
        ))
        .expect("a request")
}

fn get(uri: &str) -> Request<Body> {
    Request::builder()
        .uri(uri)
        .body(Body::empty())
        .expect("a request")
}

fn overview(token: &str) -> Request<Body> {
    Request::builder()
        .uri("/v1/my/overview")
        .header("x-ever-now-session", token)
        .body(Body::empty())
        .expect("a request")
}

/// A click-through as one visitor's browser sends it: the origin the ingress wrote and an agent.
fn click_from(id: &str, origin: &str, agent: &str) -> Request<Body> {
    Request::builder()
        .uri(format!("/out/{id}"))
        .header("x-forwarded-for", origin)
        .header("user-agent", agent)
        .body(Body::empty())
        .expect("a request")
}

/// The sorted field names of one JSON object - the shape of a payload, independent of its values.
fn keys_of(value: &Value) -> Vec<String> {
    let mut keys: Vec<String> = value
        .as_object()
        .expect("expected a JSON object")
        .keys()
        .cloned()
        .collect();
    keys.sort();
    keys
}

/// Every field name anywhere in a payload, however deeply nested. Names only, never values: a
/// seller's own URL or display text is theirs and may say anything, including "clicks".
fn key_names(value: &Value) -> Vec<String> {
    match value {
        Value::Object(map) => map
            .iter()
            .flat_map(|(key, child)| {
                let mut names = vec![key.clone()];
                names.extend(key_names(child));
                names
            })
            .collect(),
        Value::Array(items) => items.iter().flat_map(key_names).collect(),
        _ => Vec::new(),
    }
}

async fn click_rows(pool: &PgPool, link_id: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM p_profiles.link_click WHERE link_id = $1")
        .bind(link_id)
        .fetch_one(pool)
        .await
        .expect("count")
}

/// One browser clicking five times is one click; a second browser is a second; the owner reads
/// both numbers and the public reads none.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_click_counts_once_per_visitor_and_reaches_only_the_owner() {
    let Some((state, pool)) = state_with(Verdict::Pass).await else {
        return;
    };
    let (handle, token) = seller(&pool, "clk").await;
    let (status, saved, _) = send(
        &state,
        put_profile(
            &token,
            &json!([{ "kind": "website", "url": "https://clicks.example" }]),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let id = saved["links"][0]["id"].as_str().expect("an id").to_owned();
    assert_eq!(saved["links"][0]["clicks"], json!(0));
    assert_eq!(saved["links"][0]["clicks_7d"], json!(0));

    // Five requests from one browser. Every one is a 302 with the redirect headers the route
    // promises — the dedupe is on the COUNT, never on the answer (D33 §3).
    for attempt in 0..5 {
        let (status, body, headers) =
            send(&state, click_from(&id, "203.0.113.7", "Mozilla/5.0 alice")).await;
        assert_eq!(status, StatusCode::FOUND, "attempt {attempt}: {body}");
        let header = |name: &str| {
            headers
                .get(name)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned)
        };
        assert_eq!(
            header("location").as_deref(),
            Some("https://clicks.example")
        );
        assert_eq!(header("cache-control").as_deref(), Some("no-store"));
        assert_eq!(header("pragma").as_deref(), Some("no-cache"));
        assert_eq!(header("x-robots-tag").as_deref(), Some("noindex, nofollow"));
        assert!(
            header("set-cookie").is_none(),
            "the click-through sets no cookie — the dedupe is header-derived, not tracked"
        );
    }
    let (status, mine, _) = send(&state, overview(&token)).await;
    assert_eq!(status, StatusCode::OK, "{mine}");
    assert_eq!(
        mine["profile"]["links"][0]["clicks"],
        json!(1),
        "one browser, five requests, one click: {mine}"
    );
    assert_eq!(mine["profile"]["links"][0]["clicks_7d"], json!(1));
    assert_eq!(click_rows(&pool, &id).await, 1);

    // THE CONTROL: a second browser — a different origin, the same agent — is a second click.
    let (status, _, _) = send(&state, click_from(&id, "203.0.113.8", "Mozilla/5.0 alice")).await;
    assert_eq!(status, StatusCode::FOUND);
    let (_, mine, _) = send(&state, overview(&token)).await;
    assert_eq!(mine["profile"]["links"][0]["clicks"], json!(2));
    assert_eq!(mine["profile"]["links"][0]["clicks_7d"], json!(2));

    // And a request with neither header still redirects, and dedupes with the next such request:
    // an agent over curl counts the same way a browser does, once.
    for _ in 0..2 {
        let (status, _, _) = send(&state, get(&format!("/out/{id}"))).await;
        assert_eq!(status, StatusCode::FOUND);
    }
    let (_, mine, _) = send(&state, overview(&token)).await;
    assert_eq!(mine["profile"]["links"][0]["clicks"], json!(3));

    // The public read carries the link and NO count — not as zero, not as null: the key is
    // absent. Then the whole payload, so a count cannot hide under another name.
    let (status, public, _) = send(&state, get(&format!("/v1/profiles/{handle}"))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(public["links"][0]["url"], "https://clicks.example");
    assert!(
        public["links"][0].get("clicks").is_none(),
        "the public card must not carry a click count: {public}"
    );
    assert!(public["links"][0].get("clicks_7d").is_none());
    // And no count hiding under another name: the public link object carries EXACTLY these keys.
    // An exact key set is the assertion that actually holds - scanning the payload for the
    // substring "click" cannot, because the seller's own destination is `https://clicks.example`
    // and a seller is entitled to a URL with that word in it. An allowlist also catches a count
    // added later as `visits` or `hits`, which a substring scan never would.
    assert_eq!(
        keys_of(&public["links"][0]),
        [
            "id",
            "kind",
            "label",
            "url",
            "verified",
            "verified_login",
            "verified_provider",
        ]
        .map(str::to_owned)
        .to_vec(),
        "the public link object grew a field; if it is a count it must not be here: {public}"
    );
    // Nothing anywhere else in the payload is named for a click either.
    assert!(
        !key_names(&public).iter().any(|key| key.contains("click")),
        "no click-named key anywhere in the public payload: {public}"
    );
    // THE CONTROL on the absence: the owner's save response DOES carry the keys, so the public
    // read's silence is a choice and not a serializer that dropped them everywhere.
    let (_, saved, _) = send(
        &state,
        put_profile(
            &token,
            &json!([{ "kind": "website", "url": "https://clicks.example" }]),
        ),
    )
    .await;
    assert_eq!(saved["links"][0]["clicks"], json!(3), "{saved}");
    assert_eq!(saved["links"][0]["clicks_7d"], json!(3));
}

/// A held link is not tracked and not exposed: `/out/{id}` answers 404, writes no row, and the
/// public card carries neither the link nor any count.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_link_is_not_tracked_and_not_exposed() {
    let Some((held, pool)) = state_with(Verdict::Fail {
        categories: vec![Category::FraudOrSpam],
    })
    .await
    else {
        return;
    };
    let (handle, token) = seller(&pool, "held").await;
    let (status, saved, _) = send(
        &held,
        put_profile(
            &token,
            &json!([{ "kind": "website", "url": "https://held.example" }]),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["links"][0]["held"], json!(true), "{saved}");
    let held_id = saved["links"][0]["id"].as_str().expect("an id").to_owned();

    for _ in 0..3 {
        let (status, _, headers) =
            send(&held, click_from(&held_id, "203.0.113.7", "Mozilla/5.0")).await;
        assert_eq!(
            status,
            StatusCode::NOT_FOUND,
            "/out/{{id}} must not send anybody to an unscreened destination"
        );
        assert!(headers.get("location").is_none());
    }
    assert_eq!(
        click_rows(&pool, &held_id).await,
        0,
        "a refused redirect is not a click"
    );
    let (_, mine, _) = send(&held, overview(&token)).await;
    // The overview reads the PUBLIC link list, so a held link is not on it at all — which is the
    // stronger form of "not exposed": no row, no count, nothing to misread.
    assert!(
        mine["profile"]["links"]
            .as_array()
            .is_none_or(|links| links.iter().all(|l| l["id"] != held_id)),
        "a held link's count must not reach the overview: {mine}"
    );
    let (_, public, _) = send(&held, get(&format!("/v1/profiles/{handle}"))).await;
    assert!(
        !public.to_string().contains("held.example"),
        "the held destination is off the public card: {public}"
    );

    // THE CONTROL: the same card under a passing screen is live — clicked, counted, exposed to
    // the owner — so the 404 above was the hold, not a route that stopped redirecting.
    let (live, _) = state_with(Verdict::Pass)
        .await
        .expect("the pool was there a moment ago");
    let (status, saved, _) = send(
        &live,
        put_profile(
            &token,
            &json!([{ "kind": "website", "url": "https://held.example" }]),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let live_id = saved["links"][0]["id"].as_str().expect("an id").to_owned();
    let (status, _, headers) =
        send(&live, click_from(&live_id, "203.0.113.7", "Mozilla/5.0")).await;
    assert_eq!(status, StatusCode::FOUND);
    assert_eq!(
        headers.get("location").and_then(|v| v.to_str().ok()),
        Some("https://held.example")
    );
    assert_eq!(click_rows(&pool, &live_id).await, 1);
    let (_, mine, _) = send(&live, overview(&token)).await;
    assert_eq!(mine["profile"]["links"][0]["clicks"], json!(1), "{mine}");
}

/// A `HEAD`, a declared prefetch, a crawler and a chat unfurler are each sent on their way, and
/// none of them counts; the same link fetched plainly — by a browser, then by `curl` — counts.
/// The control is what makes the four zeros mean "classified" rather than "broken".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_prefetch_a_crawler_and_a_head_redirect_without_counting() {
    let Some((state, pool)) = state_with(Verdict::Pass).await else {
        return;
    };
    let (_handle, token) = seller(&pool, "unc").await;
    let (status, saved, _) = send(
        &state,
        put_profile(
            &token,
            &json!([{ "kind": "website", "url": "https://uncounted.example" }]),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let id = saved["links"][0]["id"].as_str().expect("an id").to_owned();

    // Each from a DIFFERENT visitor, so the dedupe window cannot be what keeps the count at zero.
    let head = Request::builder()
        .method("HEAD")
        .uri(format!("/out/{id}"))
        .header("x-forwarded-for", "203.0.113.1")
        .header("user-agent", "Mozilla/5.0 link-checker")
        .body(Body::empty())
        .expect("a request");
    let prefetch = Request::builder()
        .uri(format!("/out/{id}"))
        .header("x-forwarded-for", "203.0.113.2")
        .header("user-agent", "Mozilla/5.0 hovering")
        .header("sec-purpose", "prefetch")
        .body(Body::empty())
        .expect("a request");
    let crawler = click_from(
        &id,
        "203.0.113.3",
        "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)",
    );
    let unfurler = click_from(
        &id,
        "203.0.113.4",
        "Slackbot-LinkExpanding 1.0 (+https://api.slack.com/robots)",
    );
    for (what, request) in [
        ("HEAD", head),
        ("prefetch", prefetch),
        ("crawler", crawler),
        ("unfurler", unfurler),
    ] {
        let (status, body, headers) = send(&state, request).await;
        assert_eq!(
            status,
            StatusCode::FOUND,
            "{what} is still redirected: {body}"
        );
        assert_eq!(
            headers.get("location").and_then(|v| v.to_str().ok()),
            Some("https://uncounted.example"),
            "{what} goes where a click goes"
        );
        assert_eq!(
            click_rows(&pool, &id).await,
            0,
            "{what} must not write a row"
        );
    }
    let (_, mine, _) = send(&state, overview(&token)).await;
    assert_eq!(mine["profile"]["links"][0]["clicks"], json!(0), "{mine}");
    assert_eq!(mine["profile"]["links"][0]["clicks_7d"], json!(0));

    // THE CONTROL: the same link, fetched by a browser that declares nothing, counts…
    let (status, _, _) = send(
        &state,
        click_from(
            &id,
            "203.0.113.5",
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/128.0.0.0 Safari/537.36",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FOUND);
    assert_eq!(click_rows(&pool, &id).await, 1);
    // …and so does an agent over curl — the parity D62 asks for.
    let (status, _, _) = send(&state, click_from(&id, "203.0.113.6", "curl/8.7.1")).await;
    assert_eq!(status, StatusCode::FOUND);
    assert_eq!(click_rows(&pool, &id).await, 2);
    let (_, mine, _) = send(&state, overview(&token)).await;
    assert_eq!(mine["profile"]["links"][0]["clicks"], json!(2), "{mine}");
    assert_eq!(mine["profile"]["links"][0]["clicks_7d"], json!(2));
}
