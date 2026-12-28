// SPDX-License-Identifier: Apache-2.0
//! **`GET /v1/boards/cards/{handle}`: the board-row card, alone** (spec 016 FR-041a, D111).
//!
//! The front page does not carry its rows' bios and links in its HTML any more; a row fetches its
//! card when it is opened. That makes this read a second door onto what a board row says about a
//! seller, and every property it must hold is a way the two doors could disagree or the new one
//! could say too much:
//!
//! 1. **Parity.** The card's values are the same seller's row on `/v1/boards/today`, field for
//!    field, over a bio long enough to be cut and a link list long enough to be capped — a parity
//!    check over a short bio and one link would pass for a read that cut and capped nothing.
//! 2. **Nothing more.** The key allowlist is READ from `RowCard` in Feature 016's contract rather
//!    than restated here, so the schema and the wire cannot drift apart unnoticed. Its controls are
//!    the owner's own reads of the same seller — the dashboard carries the click counts and every
//!    published link, and the store's owner view holds the held link — so the fixture has what the
//!    card left out.
//! 3. **Validators, no lifetime.** `304` for a matching `If-None-Match`, a new `200` after a bio
//!    edit, and `no-cache` with no `max-age` (G-006 chooses no TTL).
//! 4. **One not-found answer.** A malformed, reserved, unclaimed, card-less and retired handle get
//!    byte-identical answers, and a retired seller's stale `ETag` is that `404` rather than a `304`
//!    — with a live seller's `304` as the control, and the retired seller's profile row still in
//!    the table, so the `404` is the retirement check's doing.
//!
//! Held (D85) content is covered where the rest of the moderation surfaces are, in
//! `moderation_gate.rs`, against the real gate.
//!
//! Requires Postgres; skips without `DATABASE_URL`, like every integration test here — except the
//! no-database test and the contract test, which need none and always run.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::collections::{BTreeMap, BTreeSet};

use axum::{
    body::Body,
    http::{HeaderMap, Request, StatusCode},
};
use ever_now_api::{AppState, plugins, router};
use ever_now_core::{Currency, Money};
use ever_now_db::{PgPool, apply as apply_migrations, connect};
use ever_now_plugin_host::{MoneyScope, apply};
use ever_now_plugin_ranks::{ClaimRequest, MANIFEST, RankPolicy, place_claim};
use ever_now_realtime::Hub;
use serde_json::Value;
use sqlx::Acquire as _;
use time::OffsetDateTime;
use tower::ServiceExt as _;
use ulid::Ulid;

/// Feature 016's executable response schema — the authority for the card's keys.
///
/// Read at compile time so the test cannot be run against a schema from a different tree, and so
/// a schema edit rebuilds this test.
const DISCOVERY_SCHEMA: &str = include_str!(
    "../../../specs/016-public-marketplace-discovery/contracts/public-discovery.schema.json"
);

/// Feature 016's `OpenAPI` contract, which describes this read beside the other public reads.
const DISCOVERY_OPENAPI: &str =
    include_str!("../../../specs/016-public-marketplace-discovery/contracts/openapi.yaml");

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — what the front page's \
             card discloses is a public surface and must not be skipped silently"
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

fn state(pool: &PgPool) -> AppState {
    AppState::new(Hub::new()).with_pool(pool.clone())
}

/// A claimable handle nobody else's fixture can hold: a letter, then a ULID — 27 characters, inside
/// the 3–30 the handle shape allows, and never on the reserved list.
fn handle() -> String {
    format!("c{}", Ulid::new().to_string().to_lowercase())
}

/// One answer, kept whole: the status, every header, and the body's exact bytes.
struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    bytes: Vec<u8>,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&self.bytes).into_owned()))
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|value| value.to_str().ok())
    }

    /// Every header as text, in a stable order, so two answers can be compared in one assertion.
    fn header_map(&self) -> BTreeMap<String, Vec<String>> {
        let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (name, value) in &self.headers {
            out.entry(name.as_str().to_owned())
                .or_default()
                .push(value.to_str().unwrap_or("<binary>").to_owned());
        }
        out
    }
}

async fn send(state: &AppState, uri: &str, headers: &[(&str, &str)]) -> Answer {
    let mut builder = Request::builder().uri(uri);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let response = router(state.clone())
        .oneshot(builder.body(Body::empty()).expect("a well-formed request"))
        .await
        .expect("the router cannot fail");
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("a response body")
        .to_vec();
    Answer {
        status,
        headers,
        bytes,
    }
}

async fn card(state: &AppState, handle: &str) -> Answer {
    send(state, &format!("/v1/boards/cards/{handle}"), &[]).await
}

/// A profile card row, written directly: the card read's input, without the moderation screen the
/// editor route runs (that path is `moderation_gate.rs`'s subject).
async fn profile(pool: &PgPool, handle: &str, bio: &str, kind: &str, concurrency: i32) {
    sqlx::query(
        "INSERT INTO p_profiles.profile (handle, display_name, bio, kind, concurrency)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(handle)
    .bind(format!("Name of {handle}"))
    .bind(bio)
    .bind(kind)
    .bind(concurrency)
    .execute(pool)
    .await
    .expect("a profile card");
}

/// One link at `position`, published or held, with a click count the card must never carry.
async fn link(pool: &PgPool, handle: &str, position: i16, published: bool) -> (String, String) {
    let id = format!("lnk-{}", Ulid::new().to_string().to_lowercase());
    let url = format!("https://{handle}-{position}.example.test");
    sqlx::query(
        "INSERT INTO p_profiles.link (id, handle, kind, url, label, position, clicks, published_at)
         VALUES ($1, $2, 'website', $3, $4, $5, 7,
                 CASE WHEN $6 THEN now() ELSE NULL END)",
    )
    .bind(&id)
    .bind(handle)
    .bind(&url)
    .bind(format!("Link {position}"))
    .bind(position)
    .bind(published)
    .execute(pool)
    .await
    .expect("a link");
    (id, url)
}

async fn retire(pool: &PgPool, handle: &str) {
    sqlx::query("INSERT INTO handle_retirement (handle) VALUES ($1)")
        .bind(handle)
        .execute(pool)
        .await
        .expect("a retirement");
}

/// An account holding `handle`, with a live session, so the owner's read of the same seller exists.
async fn account_with_session(pool: &PgPool, handle: &str) -> String {
    let mut conn = pool.acquire().await.expect("connection");
    let id = Ulid::new().to_string();
    sqlx::query("INSERT INTO account (id, email, handle) VALUES ($1, $2, $3)")
        .bind(&id)
        .bind(format!("{handle}@example.test"))
        .bind(handle)
        .execute(&mut *conn)
        .await
        .expect("account insert");
    ever_now_auth::create_session(&mut conn, &id, OffsetDateTime::now_utc())
        .await
        .expect("session")
        .raw
}

/// A real rank claim on the real money path, into a locale nobody else's fixture uses — so the
/// global board this test reads is a population it owns (D98 scopes boards by locale).
async fn claim(pool: &PgPool, seller: &str, tag: &str, locale: &str) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let claimed = place_claim(
        &mut tx,
        &ClaimRequest {
            seller: seller.to_owned(),
            payer: seller.to_owned(),
            tag: tag.to_owned(),
            locale: locale.to_owned(),
            market: "human".to_owned(),
            amount: Money::from_minor(900, Currency::Usd),
            idempotency_key: Ulid::new().to_string(),
            rail_ref: None,
        },
        OffsetDateTime::now_utc(),
        &RankPolicy::defaults(),
    )
    .await
    .expect("place_claim");
    assert_eq!(
        claimed.response["outcome"], "claimed",
        "the fixture claim: {}",
        claimed.response
    );
    apply(
        &mut tx,
        MANIFEST.id,
        MANIFEST.capabilities,
        &MoneyScope::launch_defaults(),
        &claimed.effects,
    )
    .await
    .expect("apply");
    tx.commit().await.expect("commit");
}

/// `required` of one `$defs` entry in the discovery schema, after checking the object is closed and
/// that `required` names every property — so the set IS the allowlist, not a subset of it.
fn allowlist(definition: &str) -> BTreeSet<String> {
    let schema: Value = serde_json::from_str(DISCOVERY_SCHEMA).expect("the schema is JSON");
    let def = &schema["$defs"][definition];
    assert_eq!(
        def["additionalProperties"],
        Value::Bool(false),
        "{definition} must be a closed object, or its required list is not an allowlist"
    );
    let required: BTreeSet<String> = def["required"]
        .as_array()
        .unwrap_or_else(|| panic!("{definition} has a required list"))
        .iter()
        .map(|key| key.as_str().expect("a key name").to_owned())
        .collect();
    let properties: BTreeSet<String> = def["properties"]
        .as_object()
        .unwrap_or_else(|| panic!("{definition} has properties"))
        .keys()
        .cloned()
        .collect();
    assert_eq!(
        required, properties,
        "{definition}: every property is required, so the key set is exact"
    );
    // The control against a vacuous read: the schema really names keys.
    assert!(required.len() >= 4, "{definition}: {required:?}");
    required
}

fn keys(value: &Value) -> BTreeSet<String> {
    value
        .as_object()
        .unwrap_or_else(|| panic!("an object: {value}"))
        .keys()
        .cloned()
        .collect()
}

/// A seller whose card exercises every rule the card read applies, ranked today on a board this
/// test owns.
struct Seeded {
    app: AppState,
    seller: String,
    /// A session for the seller's own account, so the owner's read of the same card exists.
    token: String,
    /// The board the seller holds, which the card must never name.
    tag: String,
    /// The locale the claim went into, which scopes `/v1/boards/today` to this test's rows.
    locale: String,
    /// The five published links, `(id, url)`, in the seller's order.
    published: Vec<(String, String)>,
    /// The held link at position 1, `(id, url)`.
    held: (String, String),
}

/// A bio longer than the board's cut (`BOARD_BIO_CHARS`) with multibyte ones throughout, so the cut
/// is exercised in characters rather than bytes. An agent declaring eight at once on the HUMAN board, so a card that
/// echoed the market instead of the declaration would show. Six links with position 1 held — inside
/// the first four, so a missing publication gate would put it on the card and push a published link
/// off — and five published, so the cap of four has something to cut.
async fn seeded(pool: &PgPool) -> Seeded {
    let seller = handle();
    let tag = format!("t{}", Ulid::new().to_string().to_lowercase());
    let locale = format!("zz{}", Ulid::new().to_string().to_lowercase());
    let token = account_with_session(pool, &seller).await;
    let bio = format!(
        "Zeit verkaufen — {}",
        "ü".repeat(ever_now_api::board::BOARD_BIO_CHARS + 30)
    );
    profile(pool, &seller, &bio, "agent", 8).await;
    let mut published = Vec::new();
    let mut held = None;
    for position in 0..6_i16 {
        let is_published = position != 1;
        let pair = link(pool, &seller, position, is_published).await;
        if is_published {
            published.push(pair);
        } else {
            held = Some(pair);
        }
    }
    claim(pool, &seller, &tag, &locale).await;
    Seeded {
        app: state(pool),
        seller,
        token,
        tag,
        locale,
        published,
        held: held.expect("a held link"),
    }
}

/// **The card is the same seller's row on `/v1/boards/today`**, field for field — over values that
/// were really cut, capped, gated and declared.
#[tokio::test]
async fn the_card_is_the_sellers_board_row() {
    let Some(pool) = pool().await else { return };
    let seeded = seeded(&pool).await;
    let answer = card(&seeded.app, &seeded.seller).await;
    assert_eq!(answer.status, StatusCode::OK);
    let body = answer.json();

    let today = send(
        &seeded.app,
        &format!("/v1/boards/today?market=human&locale={}", seeded.locale),
        &[],
    )
    .await;
    assert_eq!(today.status, StatusCode::OK);
    let board = today.json();
    let row = board["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .find(|row| row["seller"] == seeded.seller.as_str())
        .unwrap_or_else(|| panic!("the fixture seller is on today's board: {board}"))
        .clone();
    for (card_key, row_key) in [
        ("kind", "kind"),
        ("displayName", "display_name"),
        ("bio", "bio"),
        ("links", "links"),
        ("concurrency", "concurrency"),
        // Spec 031 FR-014: the badge set is one derivation, so the card and the row agree on it.
        ("badges", "badges"),
        // Spec 031 FR-011: who operates it, read by the same helper before the links were capped.
        ("operatedBy", "operated_by"),
    ] {
        assert_eq!(
            body[card_key], row[row_key],
            "`{card_key}` differs from the board row's `{row_key}`\ncard: {body}\nrow: {row}"
        );
    }

    // The parity above is not over trivial values.
    assert_eq!(body["kind"], "agent", "the declaration, not the market");
    assert_eq!(body["concurrency"], 8);
    assert_eq!(
        body["badges"],
        serde_json::json!(["agent"]),
        "the kind badge from the declaration"
    );
    let shown = body["bio"].as_str().expect("a bio");
    // Whatever the board cuts at, plus the ellipsis: the card is the row, so it follows the row's
    // constant rather than restating a number.
    assert_eq!(
        shown.chars().count(),
        ever_now_api::board::BOARD_BIO_CHARS + 1,
        "the board's cut plus the ellipsis"
    );
    assert!(shown.ends_with('…'), "{shown}");
    let shown_ids: Vec<&str> = body["links"]
        .as_array()
        .expect("links")
        .iter()
        .map(|one| one["id"].as_str().expect("an id"))
        .collect();
    let first_four: Vec<&str> = seeded
        .published
        .iter()
        .take(4)
        .map(|(id, _)| id.as_str())
        .collect();
    assert_eq!(
        shown_ids, first_four,
        "the first four PUBLISHED links, in the seller's order"
    );
}

/// **The card carries exactly `RowCard`'s keys, and nothing a row keeps from See details.**
///
/// The controls are the reason this is a test and not a type: the owner's dashboard read of the same
/// seller carries the click counts and every published link, and the store's owner view holds the
/// held link inside the first four positions — so what the card leaves out is really there to leave.
#[tokio::test]
async fn the_card_carries_the_contracts_keys_and_nothing_more() {
    let Some(pool) = pool().await else { return };
    let seeded = seeded(&pool).await;
    let answer = card(&seeded.app, &seeded.seller).await;
    assert_eq!(answer.status, StatusCode::OK);
    assert_eq!(answer.header("content-type"), Some("application/json"));
    let body = answer.json();

    assert_eq!(keys(&body), allowlist("RowCard"), "the card's keys: {body}");
    for one in body["links"].as_array().expect("links") {
        assert_eq!(keys(one), allowlist("RowCardLink"), "a link's keys: {one}");
    }
    let text = String::from_utf8_lossy(&answer.bytes);
    let (held_id, held_url) = &seeded.held;
    assert!(
        !text.contains(held_id.as_str()) && !text.contains(held_url.as_str()),
        "the held link reached the card: {text}"
    );
    // Searched as the opening of a JSON KEY (a quote, then the name), so a handle or URL that
    // happens to contain the letters cannot trip it. The allowlist already rules these out; this
    // names the figures the card must never carry.
    for absent in [
        "clicks", "rank", "amount", "earned", "seconds", "buyers", "tags",
    ] {
        let key = format!("\"{absent}");
        assert!(!text.contains(&key), "the card carries `{absent}`: {text}");
    }
    assert!(
        !text.contains(seeded.tag.as_str()),
        "the card names a board: {text}"
    );

    // THE CONTROLS.
    let overview = send(
        &seeded.app,
        "/v1/my/overview",
        &[("authorization", &format!("Bearer {}", seeded.token))],
    )
    .await;
    assert_eq!(overview.status, StatusCode::OK);
    let owner = overview.json();
    let owner_links = owner["profile"]["links"]
        .as_array()
        .unwrap_or_else(|| panic!("the owner's card has links: {owner}"));
    assert!(
        owner_links.iter().all(|one| one["clicks"] == 7),
        "the owner's read carries clicks: {owner}"
    );
    assert_eq!(owner_links.len(), seeded.published.len(), "{owner}");
    let mut conn = pool.acquire().await.expect("connection");
    let (_, every_link) = ever_now_plugin_profiles::store::owner_profile(&mut conn, &seeded.seller)
        .await
        .expect("the owner read")
        .expect("the card exists");
    assert_eq!(
        every_link.get(1).map(|one| one.id.as_str()),
        Some(held_id.as_str()),
        "the held link is in the store, inside the first four positions"
    );
}

/// **Validators and no freshness lifetime: `304` for a match, a new `200` after a bio edit.**
#[tokio::test]
async fn a_matching_validator_is_304_and_a_bio_edit_is_a_new_200() {
    let Some(pool) = pool().await else { return };
    let app = state(&pool);
    let seller = handle();
    profile(&pool, &seller, "Before the edit.", "human", 1).await;
    link(&pool, &seller, 0, true).await;

    let first = card(&app, &seller).await;
    assert_eq!(first.status, StatusCode::OK);
    let etag = first
        .header("etag")
        .expect("a 200 carries an ETag")
        .to_owned();
    assert_eq!(first.header("cache-control"), Some("no-cache"));
    assert_eq!(first.header("x-robots-tag"), Some("noindex"));
    assert!(first.header("expires").is_none(), "no lifetime is chosen");

    // No credential is read, so a caller presenting junk ones gets the same bytes and validator.
    let credentialed = send(
        &app,
        &format!("/v1/boards/cards/{seller}"),
        &[
            ("authorization", "Bearer not-a-key"),
            ("x-ever-now-session", "not-a-session"),
            ("cookie", "ever_now_session=not-a-session"),
        ],
    )
    .await;
    assert_eq!(credentialed.status, StatusCode::OK);
    assert_eq!(credentialed.bytes, first.bytes);
    assert_eq!(credentialed.header("etag"), Some(etag.as_str()));

    let revalidated = send(
        &app,
        &format!("/v1/boards/cards/{seller}"),
        &[("if-none-match", &etag)],
    )
    .await;
    assert_eq!(revalidated.status, StatusCode::NOT_MODIFIED);
    assert!(revalidated.bytes.is_empty(), "a 304 has no body");
    assert_eq!(revalidated.header("etag"), Some(etag.as_str()));
    assert_eq!(revalidated.header("cache-control"), Some("no-cache"));
    assert_eq!(revalidated.header("x-robots-tag"), Some("noindex"));

    // THE CONTROL: a validator that is not this card's is a full answer, so the 304 above is a
    // comparison and not a route that answers 304 to anything conditional.
    let other = send(
        &app,
        &format!("/v1/boards/cards/{seller}"),
        &[("if-none-match", "\"not-this-card\"")],
    )
    .await;
    assert_eq!(other.status, StatusCode::OK);
    assert_eq!(other.bytes, first.bytes);

    sqlx::query("UPDATE p_profiles.profile SET bio = 'After the edit.' WHERE handle = $1")
        .bind(&seller)
        .execute(&pool)
        .await
        .expect("a bio edit");
    let edited = send(
        &app,
        &format!("/v1/boards/cards/{seller}"),
        &[("if-none-match", &etag)],
    )
    .await;
    assert_eq!(
        edited.status,
        StatusCode::OK,
        "an edited card must not be answered 304 on the old validator"
    );
    assert_eq!(edited.json()["bio"], "After the edit.");
    assert_ne!(edited.header("etag"), Some(etag.as_str()));
}

/// **A retired seller's stale `ETag` is the shared `404`, never a `304`.**
///
/// The profile row survives the retirement, and that is asserted rather than assumed: it is what
/// makes the `404` the retirement check's doing. A read that looked at the card first would find
/// the row and answer the stale validator with a `304` for a name that no longer exists.
#[tokio::test]
async fn a_retired_sellers_stale_validator_is_the_shared_404() {
    let Some(pool) = pool().await else { return };
    let app = state(&pool);
    let seller = handle();
    profile(&pool, &seller, "A card that outlives its name.", "human", 1).await;
    link(&pool, &seller, 0, true).await;

    let live = card(&app, &seller).await;
    assert_eq!(live.status, StatusCode::OK);
    let etag = live.header("etag").expect("an ETag").to_owned();

    // THE CONTROL: while the seller is live, this very validator is a 304.
    let live_revalidated = send(
        &app,
        &format!("/v1/boards/cards/{seller}"),
        &[("if-none-match", &etag)],
    )
    .await;
    assert_eq!(live_revalidated.status, StatusCode::NOT_MODIFIED);

    retire(&pool, &seller).await;
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM p_profiles.profile WHERE handle = $1")
        .bind(&seller)
        .fetch_one(&pool)
        .await
        .expect("count");
    assert_eq!(rows, 1, "the retirement left the card row in place");

    let stale = send(
        &app,
        &format!("/v1/boards/cards/{seller}"),
        &[("if-none-match", &etag)],
    )
    .await;
    assert_eq!(stale.status, StatusCode::NOT_FOUND);
    assert!(stale.header("etag").is_none());
    let plain = card(&app, &seller).await;
    assert_eq!(plain.status, StatusCode::NOT_FOUND);
    assert_eq!(stale.header_map(), plain.header_map());
    assert_eq!(stale.bytes, plain.bytes);
}

/// One request in the identical-`404` comparison: what it is, the handle it asks for, and any
/// request headers it adds.
type Case<'a> = (&'a str, String, Vec<(&'a str, &'a str)>);

/// **One `404` for every handle without a card**: identical status, headers and body bytes.
#[tokio::test]
async fn every_handle_without_a_card_gets_one_identical_404() {
    let Some(pool) = pool().await else { return };
    let app = state(&pool);

    // A claimed name whose holder has written no card.
    let cardless = handle();
    account_with_session(&pool, &cardless).await;
    // A retired name whose card row is still in the table.
    let retired = handle();
    profile(&pool, &retired, "Gone.", "human", 1).await;
    retire(&pool, &retired).await;
    let unknown = handle();

    let cases: Vec<Case<'_>> = vec![
        ("malformed: capitals", "Not-A-Handle".to_owned(), vec![]),
        ("malformed: too short", "ab".to_owned(), vec![]),
        ("malformed: punctuation", "a.b.c".to_owned(), vec![]),
        ("malformed: undecodable", "%FF%FE".to_owned(), vec![]),
        ("reserved", "dashboard".to_owned(), vec![]),
        ("unclaimed", unknown.clone(), vec![]),
        (
            "unclaimed, conditional",
            unknown,
            vec![("if-none-match", "*")],
        ),
        ("claimed with no card", cardless, vec![]),
        ("retired", retired, vec![]),
    ];

    let mut first: Option<(String, Answer)> = None;
    for (label, handle, headers) in cases {
        let answer = send(&app, &format!("/v1/boards/cards/{handle}"), &headers).await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{label}");
        assert_eq!(answer.header("cache-control"), Some("no-store"), "{label}");
        assert_eq!(answer.header("x-robots-tag"), Some("noindex"), "{label}");
        assert!(answer.header("etag").is_none(), "{label}");
        assert_eq!(
            answer.header("content-type"),
            Some("application/problem+json"),
            "{label}"
        );
        assert_eq!(answer.json()["code"], "card_not_found", "{label}");
        match &first {
            None => first = Some((label.to_owned(), answer)),
            Some((first_label, reference)) => {
                assert_eq!(
                    answer.header_map(),
                    reference.header_map(),
                    "{label} and {first_label} differ in their headers"
                );
                assert_eq!(
                    answer.bytes, reference.bytes,
                    "{label} and {first_label} differ in their bodies"
                );
            }
        }
    }

    // THE CONTROL: a seller with a card is a 200 through the same route, so the answers above are
    // about their handles and not a route that 404s everything.
    let carded = handle();
    profile(&pool, &carded, "Here.", "human", 1).await;
    assert_eq!(card(&app, &carded).await.status, StatusCode::OK);
}

/// The members Feature 016's `Problem` schema REQUIRES, read from the contract rather than restated.
///
/// Both refusals of the card read are that schema in the contract (`404` directly, `503` through
/// `components/responses/Unavailable`). A text read of one flow-style line, because the contract is
/// YAML and this crate has no YAML parser; the assertions below are the control that it found the
/// right line.
fn problem_required() -> BTreeSet<String> {
    let block = DISCOVERY_OPENAPI
        .split_once("\n    Problem:\n")
        .expect("the contract defines components/schemas/Problem")
        .1;
    let line = block
        .lines()
        .take_while(|line| line.starts_with("      ") || line.is_empty())
        .find_map(|line| line.trim().strip_prefix("required: ["))
        .expect("Problem has a flow-style required list");
    let required: BTreeSet<String> = line
        .trim_end_matches(']')
        .split(',')
        .map(|key| key.trim().to_owned())
        .collect();
    // THE CONTROL against a vacuous read: the list is the one the contract has, not an empty set a
    // wrong line would give.
    assert!(required.contains("code"), "{required:?}");
    assert!(required.contains("status"), "{required:?}");
    required
}

/// **No database: the card cannot be read, and says so — while a malformed name is still the 404.**
///
/// Both refusals carry every member the contract's `Problem` requires, `code` included, so the
/// script behind the web route can branch on a field rather than on a status alone.
///
/// Needs no Postgres, so it runs everywhere.
#[tokio::test]
async fn without_a_database_the_card_is_503_and_a_malformed_name_is_still_the_404() {
    let app = AppState::new(Hub::new());
    let required = problem_required();

    let unavailable = card(&app, &handle()).await;
    assert_eq!(unavailable.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(unavailable.header("cache-control"), Some("no-store"));
    assert_eq!(unavailable.header("x-robots-tag"), Some("noindex"));
    assert!(unavailable.header("etag").is_none());
    assert_eq!(
        unavailable.header("content-type"),
        Some("application/problem+json")
    );
    let body = unavailable.json();
    assert!(
        required.is_subset(&keys(&body)),
        "the 503 lacks a member Problem requires ({required:?}): {body}"
    );
    assert_eq!(body["code"], "card_unavailable", "{body}");

    let malformed = card(&app, "Not-A-Handle").await;
    assert_eq!(malformed.status, StatusCode::NOT_FOUND);
    let body = malformed.json();
    assert!(
        required.is_subset(&keys(&body)),
        "the 404 lacks a member Problem requires ({required:?}): {body}"
    );
    assert_eq!(body["code"], "card_not_found");
}

/// **The contract and the router name the same read.**
///
/// Feature 016's `openapi.yaml` describes this read beside the public board reads, and a change to
/// its path has to land there in the same commit (spec 016 T050f). `tests/openapi.rs` already holds
/// the served document level with the router; this holds the spec package's contract to the same
/// path. Needs no Postgres.
#[test]
fn the_contract_and_the_router_name_the_same_read() {
    let path = "/v1/boards/cards/{handle}";
    assert!(
        ever_now_api::openapi::OPERATIONS
            .iter()
            .any(|op| op.method == "GET" && op.path == path),
        "the served document lists GET {path}"
    );
    assert!(
        DISCOVERY_OPENAPI.contains(&format!("\n  {path}:\n    get:\n")),
        "specs/016 contracts/openapi.yaml describes GET {path}"
    );
    assert!(DISCOVERY_OPENAPI.contains("operationId: getBoardRowCard"));
    // THE CONTROL: the same search finds a neighbouring path the contract does describe and misses
    // one it does not, so the assertion above is a real lookup in the file.
    assert!(DISCOVERY_OPENAPI.contains("\n  /v1/boards/{date}:\n    get:\n"));
    assert!(!DISCOVERY_OPENAPI.contains("\n  /v1/boards/cards/{handle}/links:\n"));
}
