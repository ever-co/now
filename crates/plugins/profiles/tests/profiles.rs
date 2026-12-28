// SPDX-License-Identifier: Apache-2.0
//! The identity card against real Postgres: the D45 link regime, the stable click identity,
//! and the click counter.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use ever_now_db::{apply as apply_migrations, connect};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_profiles::MIGRATIONS;
use ever_now_plugin_profiles::store::{
    BURST_LIMIT, BURST_WINDOW, ClickThrough, DEDUPE_WINDOW, MAX_LINKS, NewLink, NewProfile,
    RECENT_WINDOW, all_links, click, destination, owner_profile, profile, profiles, publish_link,
    recent_clicks, replace_links, set_avatar, upsert_profile, validate_links, validate_profile,
    visitor_key,
};
use ever_now_plugin_profiles::verify::{ConnectConfig, Proof, Provider, mark_verified};
use sqlx::PgPool;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the profile lane is a public surface"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    apply_migrations(
        &pool,
        &MigrationSet {
            schema: "p_profiles",
            migrations: MIGRATIONS,
        },
    )
    .await
    .expect("profiles migrations");
    Some(pool)
}

fn unique(label: &str) -> String {
    // A clock alone is not unique. Tests in one binary run CONCURRENTLY, so two calls can read
    // the same nanosecond — and then two ids a test believes are distinct are one id, the second
    // insert fails on a key it believed was fresh, and the failure reads as a product defect.
    //
    // 🔴 The counter is a SEPARATE FIELD, not added to the clock. Adding it looked right and is
    // not: a sum is one number two different pairs can reach — a call at tick T with counter 5
    // and a call at tick T+2 with counter 3 render the same string. A concurrency test meets it
    // only by chance (2 in 2000), so it can pass a test written to prove it cannot happen.
    //
    // Rendered side by side the pair is injective, because the counter alone already is: every
    // caller gets its own value from one atomic. The clock is what keeps ids fresh across RUNS;
    // the counter is what keeps them distinct within one.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{label}-{nanos}-{seq}")
}

fn link(kind: &str, url: &str, label: Option<&str>) -> NewLink {
    NewLink {
        kind: kind.to_owned(),
        url: url.to_owned(),
        label: label.map(str::to_owned),
        // These tests are about link IDENTITY and the click counter, so their links are the
        // already-screened case. `held_link` below is the other one, and it is what proves the
        // publication gate rather than assuming it.
        published: true,
    }
}

/// A link the screen has NOT cleared.
fn held_link(kind: &str, url: &str) -> NewLink {
    NewLink {
        kind: kind.to_owned(),
        url: url.to_owned(),
        label: None,
        published: false,
    }
}

fn now() -> time::OffsetDateTime {
    time::OffsetDateTime::now_utc()
}

#[tokio::test]
async fn a_profile_round_trips_with_typed_links_in_order() {
    let Some(pool) = pool().await else { return };
    let handle = unique("maya");
    let mut conn = pool.acquire().await.expect("connection");

    upsert_profile(
        &mut conn,
        &handle,
        &NewProfile::new("human", Some("Maya Chen"), Some("I fix Rust.")),
    )
    .await
    .expect("upsert");
    let saved = replace_links(
        &mut conn,
        &handle,
        &[
            link("github", "https://github.com/maya", None),
            link("website", "https://maya.dev", Some("My site")),
        ],
        now(),
    )
    .await
    .expect("links");
    assert_eq!(saved.len(), 2);

    let (card, links) = profile(&mut conn, &handle)
        .await
        .expect("read")
        .expect("the profile just written must exist");
    assert_eq!(card.display_name.as_deref(), Some("Maya Chen"));
    assert_eq!(card.kind, "human");
    assert_eq!(links[0].kind, "github");
    assert_eq!(links[1].label.as_deref(), Some("My site"));
    assert!(
        links
            .iter()
            .all(|l| l.verified_at.is_none() && l.clicks == 0)
    );

    // A seller nobody wrote a card for reads as None — the normal state of the whole corpus.
    let missing = profile(&mut conn, &unique("nobody")).await.expect("read");
    assert!(missing.is_none());
}

#[tokio::test]
async fn an_edit_preserves_the_click_identity_of_unchanged_links() {
    let Some(pool) = pool().await else { return };
    let handle = unique("ravi");
    let mut conn = pool.acquire().await.expect("connection");

    upsert_profile(&mut conn, &handle, &NewProfile::new("agent", None, None))
        .await
        .expect("upsert");
    let first = replace_links(
        &mut conn,
        &handle,
        &[
            link("github", "https://github.com/ravi", None),
            link("website", "https://ravi.example", None),
        ],
        now(),
    )
    .await
    .expect("links");
    let github_id = first[0].id.clone();

    // The world clicks the GitHub link twice. No visitor key, so both land: this test is about
    // identity surviving an edit, and `a_click_counts_once_per_visitor_inside_the_window` below
    // owns the dedupe.
    for _ in 0..2 {
        let through = click(&mut conn, &github_id, None, now())
            .await
            .expect("click");
        assert_eq!(
            through,
            Some(ClickThrough {
                url: "https://github.com/ravi".to_owned(),
                counted: true,
            })
        );
    }

    // The seller reorders the card and swaps the website for a new one.
    let second = replace_links(
        &mut conn,
        &handle,
        &[
            link("website", "https://new.example", None),
            link("github", "https://github.com/ravi", None),
        ],
        now(),
    )
    .await
    .expect("relink");

    let github = second
        .iter()
        .find(|l| l.kind == "github")
        .expect("github survives");
    assert_eq!(
        github.id, github_id,
        "an unchanged link keeps its /out identity across edits"
    );
    assert_eq!(github.clicks, 2, "and its click history");
    let website = second
        .iter()
        .find(|l| l.kind == "website")
        .expect("website");
    assert_ne!(
        website.id, first[1].id,
        "a changed URL is a NEW link — the old identity must not point somewhere else"
    );
    assert_eq!(website.clicks, 0);

    // The replaced link's old id is gone: an honest None, never a redirect to the wrong place.
    let stale = click(&mut conn, &first[1].id, None, now())
        .await
        .expect("click");
    assert!(stale.is_none());
}

#[tokio::test]
async fn the_link_regime_refuses_what_d45_forbids() {
    let over_cap: Vec<NewLink> = (0..=MAX_LINKS)
        .map(|i| link("website", &format!("https://example.com/{i}"), None))
        .collect();
    assert!(validate_links(&over_cap).is_err(), "the cap is a cap");
    assert!(
        validate_links(&[link("myspace", "https://example.com", None)]).is_err(),
        "unknown types are refused, not stored"
    );
    assert!(
        validate_links(&[link("website", "ftp://example.com", None)]).is_err(),
        "http(s) only"
    );
    assert!(
        validate_links(&[link("website", "https://exa mple.com", None)]).is_err(),
        "no whitespace smuggling"
    );
    assert!(
        validate_links(&[link(
            "website",
            "https://example.com",
            Some(&"x".repeat(61))
        )])
        .is_err(),
        "labels are capped"
    );
    assert!(
        validate_links(&[link("github", "https://github.com/ok", Some("GitHub"))]).is_ok(),
        "the control: a clean link passes"
    );

    // D45 §3's agent set. Without it, an agent's card could publish LinkedIn and Calendly
    // — the example D45 calls meaningless, and a human-scheduling tool — but not the endpoint, the
    // docs, the model card or the repository a buyer needs in order to evaluate or reach it.
    for kind in [
        "mcp",
        "api",
        "docs",
        "model_card",
        "repo",
        "status",
        "operating_org",
    ] {
        assert!(
            validate_links(&[link(kind, "https://mcp.atlas.example.com", None)]).is_ok(),
            "an agent must be able to publish its {kind}"
        );
    }
    assert!(
        validate_links(&[link("mcp-endpoint", "https://example.com", None)]).is_err(),
        "the control: the list is still an allowlist, not free text"
    );

    // Kind-agnostic: the LINK type is validated, never against the profile kind. A card that
    // switches species must not lose links it already holds, so a human may hold an agent type
    // and an agent a human one — which set is OFFERED is the editor's question, not the store's.
    assert!(
        validate_links(&[
            link("linkedin", "https://linkedin.com/in/x", None),
            link("mcp", "https://mcp.example.com", None),
        ])
        .is_ok(),
        "the store keeps what is stored"
    );
}

/// 🔒 The publication gate, at the store — where every public surface inherits it.
///
/// A held link must be invisible on the card AND unreachable through `/out/{id}`. The second half
/// is the one a "hide it from the card" fix would miss: that endpoint does not display a
/// destination, it 302s the visitor to it, so a hidden card entry still leaves the destination
/// reachable by anyone holding the id.
///
/// Every assertion is paired with a published control, so "invisible" is a fact about the hold
/// rather than about a reader that returns nothing.
#[tokio::test]
async fn a_held_link_is_invisible_on_the_card_and_unreachable_through_the_redirect() {
    let Some(pool) = pool().await else { return };
    let handle = unique("nadia");
    let mut conn = pool.acquire().await.expect("connection");

    upsert_profile(
        &mut conn,
        &handle,
        &NewProfile::new("human", Some("Nadia"), None),
    )
    .await
    .expect("upsert");
    let saved = replace_links(
        &mut conn,
        &handle,
        &[
            link("github", "https://github.com/nadia", None),
            held_link("website", "https://held.example"),
        ],
        now(),
    )
    .await
    .expect("links");
    assert_eq!(
        saved.len(),
        2,
        "both rows are STORED — only one is published"
    );
    let published_id = saved[0].id.clone();
    let held_id = saved[1].id.clone();

    // The public read: one link, and it is the cleared one.
    let (_, public) = profile(&mut conn, &handle)
        .await
        .expect("read")
        .expect("a card");
    assert_eq!(public.len(), 1, "the held destination is off the card");
    assert_eq!(public[0].url, "https://github.com/nadia");

    // The owner read: both, marked.
    let (_, owned) = owner_profile(&mut conn, &handle)
        .await
        .expect("read")
        .expect("a card");
    assert_eq!(owned.len(), 2, "the seller sees their own held link");
    assert!(owned.iter().any(|l| !l.is_published()));
    assert_eq!(all_links(&mut conn, &handle).await.expect("all").len(), 2);

    // The redirect: the held id resolves to nothing, and the counter does not tick.
    assert!(
        click(&mut conn, &held_id, Some("a-visitor"), now())
            .await
            .expect("click")
            .is_none(),
        "/out/{{id}} must not send a visitor to an unscreened destination"
    );
    // The control: the published id DOES resolve, so the None above is the hold rather than a
    // click() that stopped working.
    assert_eq!(
        click(&mut conn, &published_id, Some("a-visitor"), now())
            .await
            .expect("click"),
        Some(ClickThrough {
            url: "https://github.com/nadia".to_owned(),
            counted: true,
        })
    );
    let held_row = all_links(&mut conn, &handle)
        .await
        .expect("all")
        .into_iter()
        .find(|l| l.id == held_id)
        .expect("the held row still exists");
    assert_eq!(held_row.clicks, 0, "a refused redirect is not a click");
    // …and not a row either. The counter and the ledger are two places a held click could leak
    // into the seller's numbers, so both are asserted, each beside its published control.
    assert_ledger_follows_the_hold(&mut conn, &handle, &held_id, &published_id).await;

    // A staff approval publishes it, and every surface follows without further ceremony.
    assert!(
        publish_link(&mut conn, &held_id, now())
            .await
            .expect("publish"),
        "the first publication changes a row"
    );
    assert!(
        !publish_link(&mut conn, &held_id, now())
            .await
            .expect("publish"),
        "publishing an already-published link changes nothing, and says so"
    );
    let (_, public) = profile(&mut conn, &handle)
        .await
        .expect("read")
        .expect("a card");
    assert_eq!(public.len(), 2, "approval puts it on the card");
    assert_eq!(
        click(&mut conn, &held_id, Some("a-visitor"), now())
            .await
            .expect("click"),
        Some(ClickThrough {
            url: "https://held.example".to_owned(),
            counted: true,
        })
    );
}

/// How many click rows one link has — the ledger side of the counter, read directly because the
/// store deliberately exposes no per-link row read (spec 018 FR-071: sellers get aggregates).
async fn click_rows(conn: &mut sqlx::PgConnection, link_id: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM p_profiles.link_click WHERE link_id = $1")
        .bind(link_id)
        .fetch_one(conn)
        .await
        .expect("count")
}

/// The ledger side of the hold, read beside the counter: no row for the held id, one for the
/// published control, the seven-day read agrees with both, and the uncounted read — what a
/// prefetch or a crawler is answered from — holds the same line without recording anything.
async fn assert_ledger_follows_the_hold(
    conn: &mut sqlx::PgConnection,
    handle: &str,
    held_id: &str,
    published_id: &str,
) {
    assert_eq!(
        click_rows(conn, held_id).await,
        0,
        "a refused redirect writes no click row"
    );
    assert_eq!(click_rows(conn, published_id).await, 1);
    let recent = recent_clicks(conn, handle, now() - RECENT_WINDOW)
        .await
        .expect("recent");
    assert_eq!(recent.get(published_id), Some(&1));
    assert_eq!(
        recent.get(held_id),
        None,
        "the seven-day read has nothing for a held link"
    );
    assert!(
        destination(conn, held_id).await.expect("read").is_none(),
        "the uncounted read must not resolve a held id either"
    );
    assert_eq!(
        destination(conn, published_id)
            .await
            .expect("read")
            .as_deref(),
        Some("https://github.com/nadia")
    );
    assert_eq!(
        click_rows(conn, published_id).await,
        1,
        "the uncounted read records nothing"
    );
}

/// A seller with one published link: `(handle, link id)`, for the tests about what one link's
/// ledger records.
async fn one_link(conn: &mut sqlx::PgConnection, label: &str) -> (String, String) {
    let handle = unique(label);
    upsert_profile(
        conn,
        &handle,
        &NewProfile::new("human", Some("Counted"), None),
    )
    .await
    .expect("upsert");
    let saved = replace_links(
        conn,
        &handle,
        &[link("website", "https://counted.example", None)],
        now(),
    )
    .await
    .expect("links");
    (handle, saved[0].id.clone())
}

/// A click through `one_link`'s link as the store reports one that landed.
fn counted() -> ClickThrough {
    ClickThrough {
        url: "https://counted.example".to_owned(),
        counted: true,
    }
}

/// …and one that was redirected without moving anything.
fn repeated() -> ClickThrough {
    ClickThrough {
        url: "https://counted.example".to_owned(),
        counted: false,
    }
}

/// Four SIMULTANEOUS clicks from one visitor on one link are one click.
///
/// This is the property `click`'s `FOR UPDATE` exists for, and the only one a sequential test
/// cannot show: without the row lock all four transactions run the dedupe `SELECT` before any of
/// them has inserted, every one reads "no repeat", and the seller's counter goes to four. A page
/// that opens a link in several tabs, or a browser retrying a slow redirect, produces exactly
/// this shape. Each task takes its own pooled connection and its own transaction, because a
/// single connection cannot race itself and would pass no matter what the lock did.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_clicks_from_one_visitor_count_once() {
    let Some(pool) = pool().await else { return };
    let (handle, id) = {
        let mut conn = pool.acquire().await.expect("connection");
        one_link(&mut conn, "race").await
    };
    let t0 = now();
    let alice = visitor_key(t0.date(), Some("203.0.113.9"), Some("Mozilla/5.0 racer"));

    let mut running = Vec::new();
    for _ in 0..4 {
        let pool = pool.clone();
        let alice = alice.clone();
        let id = id.clone();
        running.push(tokio::spawn(async move {
            let mut conn = pool.acquire().await.expect("connection");
            let mut tx = sqlx::Acquire::begin(&mut *conn).await.expect("begin");
            let through = click(&mut tx, &id, Some(&alice), t0).await.expect("click");
            tx.commit().await.expect("commit");
            through.expect("a published link redirects").counted
        }));
    }
    let mut counted = 0_i64;
    for task in running {
        if task.await.expect("task") {
            counted += 1;
        }
    }

    assert_eq!(
        counted, 1,
        "four simultaneous clicks from one visitor are one click"
    );
    // The counter, the ledger and the returned verdicts all agree - a `counted` that was right
    // while the table held four rows would be the same bug wearing a passing assertion.
    let mut conn = pool.acquire().await.expect("connection");
    assert_eq!(click_rows(&mut conn, &id).await, 1);
    let links = all_links(&mut conn, &handle).await.expect("all");
    assert_eq!(links[0].clicks, 1);
}

/// One visitor's repeat clicks inside [`DEDUPE_WINDOW`] are ONE click — redirected every time,
/// counted once — and a click after the window, or from a second visitor, is another.
///
/// The clock is passed in, so the window's edge is asserted exactly rather than slept for.
#[tokio::test]
async fn a_click_counts_once_per_visitor_inside_the_window() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let (handle, id) = one_link(&mut conn, "dedupe").await;
    let t0 = now();
    let alice = visitor_key(t0.date(), Some("203.0.113.7"), Some("Mozilla/5.0 alice"));

    assert_eq!(
        click(&mut conn, &id, Some(&alice), t0)
            .await
            .expect("click"),
        Some(counted())
    );
    // A reload thirty seconds later: the same destination, nothing recorded.
    assert_eq!(
        click(
            &mut conn,
            &id,
            Some(&alice),
            t0 + time::Duration::seconds(30)
        )
        .await
        .expect("click"),
        Some(repeated()),
        "a repeat inside the window redirects without counting"
    );
    // At the window's far edge, still a repeat; one second past it, a visit.
    assert_eq!(
        click(&mut conn, &id, Some(&alice), t0 + DEDUPE_WINDOW)
            .await
            .expect("click"),
        Some(repeated())
    );
    assert_eq!(
        click(
            &mut conn,
            &id,
            Some(&alice),
            t0 + DEDUPE_WINDOW + time::Duration::seconds(1)
        )
        .await
        .expect("click"),
        Some(counted()),
        "a visitor who comes back after the window has come back"
    );
    // THE CONTROL on the dedupe: a second visitor — same agent, another origin — inside alice's
    // window is a second click, so "repeated" above was the key and not a counter that stopped.
    let bob = visitor_key(t0.date(), Some("203.0.113.8"), Some("Mozilla/5.0 alice"));
    assert_eq!(
        click(&mut conn, &id, Some(&bob), t0 + time::Duration::seconds(30))
            .await
            .expect("click"),
        Some(counted())
    );

    // Three counted, from six requests; the counter and the ledger agree, and so does the window.
    let links = all_links(&mut conn, &handle).await.expect("all");
    assert_eq!(links[0].clicks, 3);
    assert_eq!(click_rows(&mut conn, &id).await, 3);
    let recent = recent_clicks(&mut conn, &handle, t0 - RECENT_WINDOW)
        .await
        .expect("recent");
    assert_eq!(recent.get(&id), Some(&3));
}

/// [`BURST_LIMIT`] distinct visitors in one [`BURST_WINDOW`] count; the next does not, until the
/// window has passed — and is redirected regardless.
#[tokio::test]
async fn a_burst_above_the_per_link_ceiling_redirects_without_counting() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let (handle, id) = one_link(&mut conn, "burst").await;
    let t0 = now();
    let visitor = |n: i64| {
        visitor_key(
            t0.date(),
            Some(&format!("198.51.100.{n}")),
            Some("Mozilla/5.0 rotating"),
        )
    };

    // Every visitor is new, so the per-visitor window sees nothing; only the ceiling can.
    for n in 0..BURST_LIMIT {
        assert_eq!(
            click(&mut conn, &id, Some(&visitor(n)), t0)
                .await
                .expect("click"),
            Some(counted()),
            "visitor {n} is under the ceiling"
        );
    }
    let extra = visitor_key(
        t0.date(),
        Some("198.51.100.250"),
        Some("Mozilla/5.0 rotating"),
    );
    assert_eq!(
        click(
            &mut conn,
            &id,
            Some(&extra),
            t0 + time::Duration::seconds(10)
        )
        .await
        .expect("click"),
        Some(repeated()),
        "the click above the ceiling is redirected and not counted"
    );
    assert_eq!(click_rows(&mut conn, &id).await, BURST_LIMIT);
    let links = all_links(&mut conn, &handle).await.expect("all");
    assert_eq!(links[0].clicks, BURST_LIMIT);

    // THE CONTROL: once the window has passed, the same visitor counts — the ceiling is a rate,
    // not a cap, and the refused click left no row that could now read as a repeat.
    assert_eq!(
        click(
            &mut conn,
            &id,
            Some(&extra),
            t0 + BURST_WINDOW + time::Duration::seconds(1)
        )
        .await
        .expect("click"),
        Some(counted())
    );
    assert_eq!(click_rows(&mut conn, &id).await, BURST_LIMIT + 1);
}

/// The seven-day figure is a window and the counter is all time: a click older than the window
/// is on one and off the other, and the two are not two names for one number.
#[tokio::test]
async fn the_recent_read_is_a_window_and_the_counter_is_all_time() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let (handle, id) = one_link(&mut conn, "window").await;
    let t0 = now();
    let long_ago = t0 - RECENT_WINDOW - time::Duration::days(1);

    assert_eq!(
        click(&mut conn, &id, Some("old-visitor"), long_ago)
            .await
            .expect("click"),
        Some(counted())
    );
    assert_eq!(
        click(&mut conn, &id, Some("new-visitor"), t0)
            .await
            .expect("click"),
        Some(counted())
    );
    let links = all_links(&mut conn, &handle).await.expect("all");
    assert_eq!(links[0].clicks, 2, "all time counts both");
    let recent = recent_clicks(&mut conn, &handle, t0 - RECENT_WINDOW)
        .await
        .expect("recent");
    assert_eq!(
        recent.get(&id),
        Some(&1),
        "the window counts the recent one"
    );
    // THE CONTROL on the window: widened to cover the old click, it counts both.
    let wider = recent_clicks(&mut conn, &handle, long_ago - time::Duration::hours(1))
        .await
        .expect("recent");
    assert_eq!(wider.get(&id), Some(&2));
}

/// The visitor key is a day-scoped hash: deterministic within a day, different across days,
/// different across origins and agents, and never the origin or the agent itself.
#[test]
fn the_visitor_key_rotates_daily_and_is_not_an_address() {
    let day = time::Date::from_calendar_date(2026, time::Month::September, 4).expect("a date");
    let next = day.next_day().expect("a next day");
    let key = visitor_key(day, Some("203.0.113.7"), Some("Mozilla/5.0 alice"));

    assert_eq!(key.len(), 32, "128 bits, as hex");
    assert!(key.chars().all(|c| c.is_ascii_hexdigit()));
    assert_eq!(
        key,
        visitor_key(day, Some("203.0.113.7"), Some("Mozilla/5.0 alice")),
        "the same request on the same day is the same visitor"
    );
    assert_ne!(
        key,
        visitor_key(next, Some("203.0.113.7"), Some("Mozilla/5.0 alice")),
        "the key rotates at midnight UTC — it cannot follow anybody across days"
    );
    assert_ne!(
        key,
        visitor_key(day, Some("203.0.113.8"), Some("Mozilla/5.0 alice")),
        "another origin is another visitor"
    );
    assert_ne!(
        key,
        visitor_key(day, Some("203.0.113.7"), Some("Mozilla/5.0 bob")),
        "another agent is another visitor"
    );
    assert!(
        !key.contains("203.0.113.7") && !key.contains("alice"),
        "nothing the request carried survives into the key"
    );
    // Absent inputs hash as empty rather than exempting the request: a bare request dedupes
    // against other bare requests, and an origin-less request dedupes on its agent alone.
    assert_eq!(
        visitor_key(day, None, None),
        visitor_key(day, Some(""), Some(""))
    );
    assert_ne!(
        visitor_key(day, None, Some("Mozilla/5.0 alice")),
        visitor_key(day, None, Some("Mozilla/5.0 bob"))
    );
}

/// 🔒 The publication gate holds on the BULK read too — the one a board row is built from.
///
/// # Why this is its own test rather than a line in the one above
///
/// `profile` and `profiles` are two query strings with two `WHERE` clauses. sqlx will not take a
/// query built at runtime, so the gate cannot be shared between them: it is written twice, and a
/// bulk read that dropped `published_at IS NOT NULL` would put every moderation-HELD destination on
/// the busiest indexed page in the product with a live `/out/{id}` beside it — while every
/// assertion about the single-handle read stayed green. The divergence is the hazard, so the
/// assertion is about the divergence.
///
/// Each half carries its control in the same test: the same seller's PUBLISHED link must come back
/// from the same call, or "the held one is absent" would also be what a bulk read that returned
/// nothing at all reports.
#[tokio::test]
async fn a_held_link_stays_off_the_bulk_read() {
    let Some(pool) = pool().await else { return };
    let held_seller = unique("bulk-held");
    let plain_seller = unique("bulk-plain");
    let mut conn = pool.acquire().await.expect("connection");

    upsert_profile(
        &mut conn,
        &held_seller,
        &NewProfile::new(
            "human",
            Some("Held Seller"),
            Some("Sells Rust by the hour."),
        ),
    )
    .await
    .expect("upsert");
    replace_links(
        &mut conn,
        &held_seller,
        &[
            link("github", "https://github.com/held-seller", None),
            held_link("website", "https://unscreened.example"),
        ],
        now(),
    )
    .await
    .expect("links");

    // A second seller, with a card and no links, so the read is genuinely a BATCH rather than one
    // handle in a slice — and so the grouping below is proved to put each link on the right card.
    upsert_profile(
        &mut conn,
        &plain_seller,
        &NewProfile::new("agent", None, Some("No links.")),
    )
    .await
    .expect("upsert");

    // A handle nobody wrote a card for is simply absent — the normal state of most sellers, and
    // what every caller keys on.
    let absent = unique("bulk-nobody");
    let read = profiles(
        &mut conn,
        &[held_seller.clone(), plain_seller.clone(), absent.clone()],
    )
    .await
    .expect("bulk read");
    assert_eq!(read.len(), 2, "a handle with no card contributes no row");
    assert!(read.iter().all(|(card, _)| card.handle != absent));

    let (card, links) = read
        .iter()
        .find(|(card, _)| card.handle == held_seller)
        .expect("the seller with links");
    assert_eq!(card.display_name.as_deref(), Some("Held Seller"));
    assert_eq!(card.bio.as_deref(), Some("Sells Rust by the hour."));
    // THE ASSERTION THIS TEST EXISTS FOR, with its control beside it: the published destination is
    // here, the held one is not.
    assert_eq!(
        links.iter().map(|l| l.url.as_str()).collect::<Vec<_>>(),
        vec!["https://github.com/held-seller"],
        "a held destination must not reach a public board row"
    );
    assert!(
        links
            .iter()
            .all(ever_now_plugin_profiles::store::LinkRow::is_published),
        "and nothing unpublished came back under another shape"
    );

    let (plain_card, plain_links) = read
        .iter()
        .find(|(card, _)| card.handle == plain_seller)
        .expect("the seller with no links");
    assert_eq!(plain_card.kind, "agent");
    assert!(
        plain_links.is_empty(),
        "links are grouped by handle — one seller's must never land on another's card"
    );

    // The two reads agree, which is the property that keeps them from drifting apart: whatever the
    // single-handle public read shows for a seller is what the bulk read shows for them.
    let (_, single) = profile(&mut conn, &held_seller)
        .await
        .expect("read")
        .expect("a card");
    assert_eq!(
        single.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(),
        links.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(),
        "the bulk read and the single read must not disagree about what is published"
    );

    // An empty set costs no round trip and answers empty — the same contract as the auction's
    // `seller_stats`, which board composition relies on for a board with no rows.
    assert!(
        profiles(&mut conn, &[]).await.expect("empty").is_empty(),
        "an empty handle set answers empty"
    );
}

/// The bulk read returns each seller's links in the seller's own display order.
///
/// Board rows render the first few and drop the rest (`BOARD_LINKS` in the API), so "the first
/// few" has to mean the ones the seller put first rather than whatever order Postgres felt like
/// returning. The control is a save that REORDERS the same two destinations: if the read ignored
/// `position` the two halves would come back identical.
#[tokio::test]
async fn the_bulk_read_keeps_the_sellers_link_order() {
    let Some(pool) = pool().await else { return };
    let handle = unique("bulk-order");
    let mut conn = pool.acquire().await.expect("connection");
    upsert_profile(&mut conn, &handle, &NewProfile::new("human", None, None))
        .await
        .expect("upsert");

    let urls = |read: &[(ever_now_plugin_profiles::store::ProfileRow, Vec<_>)]| {
        read.iter()
            .flat_map(
                |(_, links): &(_, Vec<ever_now_plugin_profiles::store::LinkRow>)| {
                    links.iter().map(|l| l.url.clone())
                },
            )
            .collect::<Vec<_>>()
    };

    replace_links(
        &mut conn,
        &handle,
        &[
            link("github", "https://github.com/first", None),
            link("website", "https://second.example", None),
        ],
        now(),
    )
    .await
    .expect("links");
    let read = profiles(&mut conn, std::slice::from_ref(&handle))
        .await
        .expect("read");
    assert_eq!(
        urls(&read),
        vec![
            "https://github.com/first".to_owned(),
            "https://second.example".to_owned()
        ]
    );

    replace_links(
        &mut conn,
        &handle,
        &[
            link("website", "https://second.example", None),
            link("github", "https://github.com/first", None),
        ],
        now(),
    )
    .await
    .expect("relink");
    let read = profiles(&mut conn, std::slice::from_ref(&handle))
        .await
        .expect("read");
    assert_eq!(
        urls(&read),
        vec![
            "https://second.example".to_owned(),
            "https://github.com/first".to_owned()
        ],
        "the seller decides which links a row shows first"
    );
}

/// Publication survives a reorder that keeps kind+url, and does NOT survive a changed destination.
///
/// The second half is the one that matters: a link's old verdict is a statement about the old URL,
/// and carrying it onto a new one would let a seller publish anything by editing a cleared row.
#[tokio::test]
async fn publication_follows_the_destination_and_not_the_row() {
    let Some(pool) = pool().await else { return };
    let handle = unique("theo");
    let mut conn = pool.acquire().await.expect("connection");
    upsert_profile(&mut conn, &handle, &NewProfile::new("human", None, None))
        .await
        .expect("upsert");
    replace_links(
        &mut conn,
        &handle,
        &[link("website", "https://theo.example", None)],
        now(),
    )
    .await
    .expect("links");

    // A reorder that does not touch the destination: still published, without re-screening.
    let reordered = replace_links(
        &mut conn,
        &handle,
        &[
            link("github", "https://github.com/theo", None),
            link("website", "https://theo.example", None),
        ],
        now(),
    )
    .await
    .expect("relink");
    assert!(
        reordered
            .iter()
            .all(ever_now_plugin_profiles::store::LinkRow::is_published),
        "an unchanged destination keeps its clearance"
    );

    // A changed destination submitted as UNCLEARED is held, even though the row it replaces was
    // published — the caller decides, and the caller asked the screen.
    let edited = replace_links(
        &mut conn,
        &handle,
        &[held_link("website", "https://somewhere-else.example")],
        now(),
    )
    .await
    .expect("relink");
    assert_eq!(edited.len(), 1);
    assert!(
        !edited[0].is_published(),
        "a new destination cannot inherit the old one's clearance"
    );
    let (_, public) = profile(&mut conn, &handle)
        .await
        .expect("read")
        .expect("a card");
    assert!(public.is_empty(), "the card shows nothing unscreened");
}

/// D58 / spec 018 US4: **a Connect flow is the only thing that can write `verified_at`**, and a
/// proof only binds to the link it actually proves.
///
/// # Why this test exists in this shape
///
/// The checkmark is worth rendering only if it cannot be typed. The editor has never had a field
/// for it — but "the editor has no field for it" is a fact about today's code, and the assertion
/// that keeps it true has to be about BEHAVIOUR: save a card through the editor path and the link
/// comes back unverified, no matter what else the save did.
///
/// An absence assertion like that is worthless alone: a `verified_at` that nothing could ever set
/// would pass it for ever. So the control is in the same test — `verify::mark_verified` on the
/// same link DOES set it, and the badge then appears. The pair is what makes the absence a rule
/// rather than a hole.
///
/// Three more bindings, each a way a badge could be issued for something it does not prove:
///
///  - **the wrong seller** — a proof presented against somebody else's link writes nothing;
///  - **the wrong link** — a GitHub proof cannot verify the seller's `website` row;
///  - **the wrong account** — a proof for `github.com/mallory` cannot verify a link to
///    `github.com/maya`, which is the whole difference between "I connected an account" and
///    "I connected THIS account".
#[tokio::test]
#[allow(
    clippy::too_many_lines,
    reason = "the four bindings and the control that makes the absence a rule have to live in ONE \
              test — split up, each half passes for reasons the other half was there to deny. It \
              crossed the limit only when the merge gave `replace_links` its `now` argument."
)]
async fn a_connect_flow_is_the_only_writer_of_verified_at() {
    let Some(pool) = pool().await else { return };
    let handle = unique("verifier");
    let mut conn = pool.acquire().await.expect("connection");

    upsert_profile(
        &mut conn,
        &handle,
        &NewProfile::new("human", Some("Maya"), None),
    )
    .await
    .expect("upsert");
    let saved = replace_links(
        &mut conn,
        &handle,
        &[
            link("github", "https://github.com/maya", None),
            link("website", "https://maya.dev", None),
        ],
        now(),
    )
    .await
    .expect("links");
    let github_id = saved[0].id.clone();
    let website_id = saved[1].id.clone();

    // The editor wrote the whole card and verified nothing, which is the rule.
    assert!(
        saved.iter().all(|row| row.verified_at.is_none()),
        "the editor cannot claim a verification"
    );

    // GitHub's IMMUTABLE account id; the login beside it is display only (018 US4.4).
    let proof = Proof::new(Provider::GitHub, "1441234", "maya");

    // Binding 1 — somebody else's link. Nothing is written, and no error pretends otherwise.
    let stranger = unique("stranger");
    let wrote = mark_verified(&mut conn, &stranger, &github_id, &proof)
        .await
        .expect("the call succeeds and simply writes nothing");
    assert!(!wrote, "a proof does not verify a link that is not yours");

    // Binding 2 — the wrong link type. A GitHub proof says nothing about a website.
    let wrote = mark_verified(&mut conn, &handle, &website_id, &proof)
        .await
        .expect("call");
    assert!(!wrote, "a GitHub proof cannot verify a `website` link");

    // Binding 3 — the wrong account. This is the one that separates "I signed in to GitHub" from
    // "I own the account this link points at".
    let mallory = Proof::new(Provider::GitHub, "9999999", "mallory");
    let wrote = mark_verified(&mut conn, &handle, &github_id, &mallory)
        .await
        .expect("call");
    assert!(
        !wrote,
        "a proof for github.com/mallory must not verify a link to github.com/maya"
    );

    // Nothing above wrote anything — the state is still exactly what the editor left.
    let (_, links) = profile(&mut conn, &handle)
        .await
        .expect("read")
        .expect("exists");
    assert!(
        links.iter().all(|row| row.verified_at.is_none()),
        "three refused proofs and still no badge"
    );

    // THE CONTROL. The right proof, on the right link, for the right seller: the badge appears.
    // Without this the assertions above would be satisfied by a column nothing can ever set.
    let wrote = mark_verified(&mut conn, &handle, &github_id, &proof)
        .await
        .expect("call");
    assert!(wrote, "the connect flow writes the badge");
    let (_, links) = profile(&mut conn, &handle)
        .await
        .expect("read")
        .expect("exists");
    let github = links
        .iter()
        .find(|row| row.id == github_id)
        .expect("the github link");
    assert!(github.verified_at.is_some(), "verified now");
    assert_eq!(
        github.verified_subject.as_deref(),
        Some("1441234"),
        "the evidence follows the IMMUTABLE subject, not the username (018 US4.4)"
    );
    let website = links
        .iter()
        .find(|row| row.id == website_id)
        .expect("the website link");
    assert!(
        website.verified_at.is_none(),
        "one proof verifies one link, not the card"
    );

    // And the editor still cannot undo or forge it: re-saving the identical card preserves the
    // badge (that is `replace_links`' identity rule), while changing the URL drops it — because
    // the old proof is a statement about the old destination.
    let again = replace_links(
        &mut conn,
        &handle,
        &[
            link("github", "https://github.com/maya", Some("Me on GitHub")),
            link("website", "https://maya.dev", None),
        ],
        now(),
    )
    .await
    .expect("relink");
    assert!(
        again[0].verified_at.is_some(),
        "an edit that keeps the destination keeps the proof"
    );
    let moved = replace_links(
        &mut conn,
        &handle,
        &[link("github", "https://github.com/someone-else", None)],
        now(),
    )
    .await
    .expect("relink");
    assert!(
        moved[0].verified_at.is_none(),
        "a changed destination is a new link — the old proof would be a lie about it"
    );
}

/// Spec 018 US6: every write the public card shows bumps the version, so a cache
/// keyed on it cannot serve yesterday's card.
///
/// # The control
///
/// A read does not bump it. Without that, "the version changed" would be satisfied by a counter
/// that ticks on anything, which tells a cache nothing.
#[tokio::test]
async fn every_write_the_card_shows_bumps_the_version() {
    let Some(pool) = pool().await else { return };
    let handle = unique("versioned");
    let mut conn = pool.acquire().await.expect("connection");

    upsert_profile(
        &mut conn,
        &handle,
        &NewProfile::new("human", Some("V1"), None),
    )
    .await
    .expect("upsert");

    let (card, _) = profile(&mut conn, &handle)
        .await
        .expect("read")
        .expect("exists");
    let first = card.version;

    // The control: reading twice changes nothing.
    let (card, _) = profile(&mut conn, &handle)
        .await
        .expect("read")
        .expect("exists");
    assert_eq!(card.version, first, "a read is not a write");

    // Each of the three writes moves it, and each moves it FORWARD — a version that could repeat
    // would let a cache key collide across two different cards.
    upsert_profile(
        &mut conn,
        &handle,
        &NewProfile::new("human", Some("V2"), None),
    )
    .await
    .expect("upsert");
    let (card, _) = profile(&mut conn, &handle)
        .await
        .expect("read")
        .expect("exists");
    let after_card = card.version;
    assert!(
        after_card > first,
        "the card fields changed: {first} -> {after_card}"
    );

    replace_links(
        &mut conn,
        &handle,
        &[link("website", "https://v.example", None)],
        now(),
    )
    .await
    .expect("links");
    let (card, _) = profile(&mut conn, &handle)
        .await
        .expect("read")
        .expect("exists");
    let after_links = card.version;
    assert!(
        after_links > after_card,
        "the link list changed: {after_card} -> {after_links}"
    );

    set_avatar(&mut conn, &handle, Some("avatars/v.png"))
        .await
        .expect("avatar");
    let (card, _) = profile(&mut conn, &handle)
        .await
        .expect("read")
        .expect("exists");
    assert!(
        card.version > after_links,
        "the picture changed: {after_links} -> {}",
        card.version
    );
    assert_eq!(
        card.avatar_key.as_deref(),
        Some("avatars/v.png"),
        "and the key is what is stored — never a URL, never a path"
    );
}

/// The GitHub connect flow refuses cleanly when the deployment has no OAuth app, and NEVER
/// invents a verified mark in its place.
///
/// # Why this is a test rather than a comment
///
/// The tempting shortcut for an unconfigured provider is a stub that "succeeds" locally so the
/// happy path can be demonstrated. That stub is a badge nobody earned, on a public page, which is
/// the exact thing D58 exists to prevent. So the unconfigured behaviour is pinned: there is no
/// flow to start, and the refusal is the only thing that happens.
#[tokio::test]
async fn an_unconfigured_connect_flow_refuses_and_verifies_nothing() {
    let Some(pool) = pool().await else { return };
    let handle = unique("unconfigured");
    let mut conn = pool.acquire().await.expect("connection");
    upsert_profile(&mut conn, &handle, &NewProfile::new("human", None, None))
        .await
        .expect("upsert");
    let saved = replace_links(
        &mut conn,
        &handle,
        &[link("github", "https://github.com/maya", None)],
        now(),
    )
    .await
    .expect("links");

    // No credentials configured: there is no flow to start.
    let absent = ConnectConfig::from_parts(Provider::GitHub, None, None, "https://now.ever.co/cb");
    assert!(absent.is_none(), "no client id and secret means no flow");
    let half = ConnectConfig::from_parts(
        Provider::GitHub,
        Some("client-abc"),
        None,
        "https://now.ever.co/cb",
    );
    assert!(half.is_none(), "half a credential is not a credential");

    // The control: with credentials it IS configured and produces a real authorize URL carrying
    // the state it will later check — so "unconfigured" above is a verdict about the environment,
    // not about the code path being dead.
    let present = ConnectConfig::from_parts(
        Provider::GitHub,
        Some("client-abc"),
        Some("secret-xyz"),
        "https://now.ever.co/cb",
    )
    .expect("configured");
    let started = present.authorize_url("state-123");
    assert!(started.starts_with("https://github.com/login/oauth/authorize?"));
    assert!(started.contains("client_id=client-abc"));
    assert!(started.contains("state=state-123"));
    assert!(
        !started.contains("secret-xyz"),
        "the SECRET never leaves the server — it is the code exchange's, not the browser's"
    );

    // And nothing anywhere above put a badge on the link.
    let (_, links) = profile(&mut conn, &handle)
        .await
        .expect("read")
        .expect("exists");
    assert!(
        links[0].verified_at.is_none(),
        "an unconfigured deployment shows no verification, ever"
    );
    assert_eq!(saved[0].id, links[0].id);
}

/// What the BUYER brings — the one field on the card that is not about the seller.
///
/// The round trip is the point: it is a column, it survives a re-read, and a save that does not
/// mention it clears it, exactly like the name and the bio. That last part is why the field needs
/// a test rather than an eyeball — the editor submits the WHOLE card, so "absent means clear" is
/// the behaviour every surface has to be built against, and getting it silently wrong is how
/// `tagline` and `concurrency` came to be erased by every dashboard save.
#[tokio::test]
async fn the_intake_line_round_trips_and_an_absent_one_clears_it() {
    let Some(pool) = pool().await else { return };
    let handle = unique("intake");
    let mut conn = pool.acquire().await.expect("connection");

    upsert_profile(
        &mut conn,
        &handle,
        &NewProfile::new("agent", Some("ReviewBot"), Some("Reads diffs."))
            .with_intake(Some("A diff URL and a token with read scope.")),
    )
    .await
    .expect("upsert");

    let (card, _) = profile(&mut conn, &handle)
        .await
        .expect("read")
        .expect("the profile just written must exist");
    assert_eq!(
        card.intake.as_deref(),
        Some("A diff URL and a token with read scope."),
        "the intake line must survive the round trip like every other card field"
    );

    // A save that does not carry it clears it. The card is replaced wholesale, so a field the
    // editor did not send is a field the seller removed.
    upsert_profile(
        &mut conn,
        &handle,
        &NewProfile::new("agent", Some("ReviewBot"), Some("Reads diffs.")),
    )
    .await
    .expect("upsert");
    let (cleared, _) = profile(&mut conn, &handle)
        .await
        .expect("read")
        .expect("exists");
    assert_eq!(cleared.intake, None);
    // The control: the same read still sees the fields that WERE sent, so the assertion above is
    // about the intake being cleared rather than about the row vanishing.
    assert_eq!(cleared.display_name.as_deref(), Some("ReviewBot"));
}

/// The length rule, refused in words a person can act on rather than by a database error.
#[test]
fn an_intake_line_longer_than_the_card_allows_is_refused_by_name() {
    // 200 is a checklist; the bio is the paragraph. A control at exactly the cap proves the
    // refusal below is about the length and not about the field being rejected outright.
    assert!(validate_profile(None, None, None, Some(&"x".repeat(200)), "human", 1).is_ok());

    let refusal = validate_profile(None, None, None, Some(&"x".repeat(201)), "human", 1)
        .expect_err("201 characters must be refused");
    let said = refusal.to_string();
    assert!(
        said.contains("what a buyer needs to bring"),
        "the refusal must name the field the person is typing in, said as they would say it: {said}"
    );

    // Control characters are refused on this field like every other seller-typed one — a card is
    // rendered into HTML through `innerHTML`, and a newline smuggled into a one-line field is the
    // start of that story.
    assert!(validate_profile(None, None, None, Some("a\nb"), "human", 1).is_err());
}
