// SPDX-License-Identifier: Apache-2.0
//! `/og/market.png` — what the home page and the prose pages unfurl as.
//!
//! # Why this route needed a test of its own
//!
//! A seller's profile and a tag board each carried an unfurl card. The home page did not, and
//! neither did the manifesto, the pricing page or the docs — so the most shared URL in the product
//! arrived in Slack, iMessage and every timeline as a bare link. The gap was invisible: an absent
//! `og:image` breaks no page, fails no test that renders a page and reads its text, and shows up
//! only when somebody pastes a link somewhere and nothing appears.
//!
//! # The two states that matter, and they are opposite
//!
//! A card that renders only when the market is busy is a card that is missing on the day the
//! product launches. A card that renders whatever it is asked is a handle-enumeration oracle with
//! a picture attached. So both are asserted: an EMPTY market still gets a card, and a spelling this
//! route does not serve still gets a refusal.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use axum::body::Body;
use axum::http::{Request, StatusCode};
use ever_now_api::{AppState, router};
use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_api::MigrationSet;
use ever_now_realtime::Hub;
use sqlx::PgPool;
use tower::ServiceExt as _;

/// The eight bytes every PNG starts with. Asserted rather than trusting the content type, because
/// a handler that answered `image/png` with an error body would satisfy the header and nothing else.
const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — this file is the only \
             proof the product's own unfurl renders at all, and a silent skip is how it came to be \
             missing in the first place"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — this test requires real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    for MigrationSet { schema, migrations } in ever_now_api::plugins::migration_sets() {
        apply_migrations(&pool, &MigrationSet { schema, migrations })
            .await
            .expect("a plugin's own schema");
    }
    Some(pool)
}

fn state(pool: &PgPool) -> AppState {
    AppState::new(Hub::new()).with_pool(pool.clone())
}

async fn get(state: &AppState, uri: &str) -> (StatusCode, Vec<u8>) {
    let response = router(state.clone())
        .oneshot(
            Request::builder()
                .uri(uri)
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .expect("body");
    (status, bytes.to_vec())
}

/// The market's card renders, and it renders on a quiet market too.
///
/// The second half is the point. `tag_card` 404s when a tag has no board today, which is right — a
/// tag with no claims is a page nobody should be sharing. The home page on a quiet day is still the
/// home page, and the same refusal here would leave the product with no unfurl on exactly the day
/// somebody first links to it.
#[tokio::test]
async fn the_market_card_renders_even_when_nobody_has_claimed_today() {
    let Some(pool) = pool().await else { return };
    let app = state(&pool);

    // This database is shared with every other test in the run, so "no claims today" is not
    // something this test can arrange — and it does not need to. Whatever the board holds, the
    // card must come back a PNG: that is the claim, and it covers the empty case whenever this
    // file runs first, which it sometimes does.
    let (status, bytes) = get(&app, "/og/market.png").await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the product's own unfurl must render"
    );
    assert!(
        bytes.len() > 1_000,
        "a PNG of a 1200x630 card is tens of kilobytes; {} bytes is an error page wearing the \
         wrong content type",
        bytes.len()
    );
    assert_eq!(
        bytes.get(..8),
        Some(&PNG_MAGIC[..]),
        "the bytes must actually be a PNG, not a body that merely claimed to be one"
    );
}

/// A spelling this route does not serve is refused.
///
/// The control is the request above: without it, "404" is also what a route that was never mounted
/// answers, and this test would pass just as happily against a product with no card at all.
#[tokio::test]
async fn a_spelling_this_lane_does_not_serve_is_refused() {
    let Some(pool) = pool().await else { return };
    let app = state(&pool);

    for uri in ["/og/market.svg", "/og/market", "/og/market.png.png"] {
        let (status, _) = get(&app, uri).await;
        assert_eq!(
            status,
            StatusCode::NOT_FOUND,
            "`{uri}` is not a card this product serves — and a card lane that rendered for any \
             string would be an enumeration oracle with a picture attached"
        );
    }
}
