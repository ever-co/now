// SPDX-License-Identifier: Apache-2.0
//! The sharing lanes: `/og/{handle}.png`, `/og/tag/{slug}.png`, and the badge at
//! `/badge/{handle}.svg` + `/badge/{handle}.json`.
//!
//! This module fetches and phrases; the share plugin draws. Each surface states only what the page
//! it stands for already shows — a price that is on the market page, a rank that is on the
//! board — because an unfurl that promises what the click cannot find is a tiny lie at scale.
//! The seller lookup is shared for exactly that reason: three surfaces reading three copies of it
//! would drift, and each would look right on its own while contradicting the others.
//!
//! 404 discipline mirrors the HTML routes exactly: a name that is reserved, malformed, or held
//! by nobody unfurls as nothing and badges as nothing. A probe-shaped URL must not mint a
//! plausible-looking image — that would be handle enumeration with a picture attached.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::{StatusCode, header},
    response::IntoResponse,
};
use ever_now_plugin_share::badge::{Badge, render_badge, shields_badge};
use ever_now_plugin_share::card::{
    CardImage, CardMark, ProfileCard, TagCard, render_profile_card, render_tag_card,
};
use ever_now_plugin_share::moment::{Moment, MomentCard, render_moment_card};
use sqlx::Row as _;
use time::OffsetDateTime;

use crate::AppState;
use crate::board::{Market, default_market};

fn service_unavailable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// Minor units as display money — the API's own copy of the web's digit-math rule (no floats).
/// Money as a card prints it — grouped, because the page beside it groups.
///
/// The web renders these figures through `Intl.NumberFormat`, so a board reads `$3,057.63` while
/// the card of that same board read `$3057.63`. Nobody would call that a bug and everybody would
/// see it: the card is the product's first impression, sitting next to the page it came from, and
/// four undivided digits are the difference between a rendered figure and a printed integer.
///
/// Grouping is inserted by hand rather than by a formatting crate: the cards already carry their
/// own money formatter for the currency suffix, and one more dependency to place three commas in a
/// PNG is not a trade worth making.
fn money(minor: i64, currency: &str) -> String {
    let sign = if minor < 0 { "-" } else { "" };
    let digits = format!("{:03}", minor.abs());
    let (whole, cents) = digits.split_at(digits.len() - 2);
    let whole = group_thousands(whole);
    if currency == "USD" {
        format!("{sign}${whole}.{cents}")
    } else {
        format!("{sign}{whole}.{cents} {currency}")
    }
}

/// `"3057"` → `"3,057"`. Digits only; the caller has already split off sign and cents.
fn group_thousands(whole: &str) -> String {
    let mut out = String::with_capacity(whole.len() + whole.len() / 3);
    for (index, digit) in whole.chars().enumerate() {
        // Counting from the LEFT, a separator goes before every digit whose distance from the end
        // is a multiple of three — which is the same rule as "every third from the right" without
        // needing to reverse the string twice to say it.
        if index > 0 && (whole.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// `name.png` → `name`, or `None` — the only spelling these lanes answer.
fn png_stem(name: &str) -> Option<&str> {
    name.strip_suffix(".png").filter(|stem| !stem.is_empty())
}

/// `name.svg` → `name`, the badge lane's one spelling.
///
/// Deliberately its own function rather than one parser taking an extension: two lanes that answer
/// different bytes should not share a parser whose behaviour depends on a string a caller passed
/// in. A `.png` reaching the badge lane must 404, and it does.
fn svg_stem(name: &str) -> Option<&str> {
    name.strip_suffix(".svg").filter(|stem| !stem.is_empty())
}

/// The handle in `{handle}.json`, or `None` when the name is not that shape.
///
/// Beside `svg_stem` rather than folded into it: one route path serves two representations and the
/// EXTENSION is what picks between them, so a name that ends in neither must 404 rather than being
/// served whichever the code happened to try first.
fn json_stem(name: &str) -> Option<&str> {
    name.strip_suffix(".json").filter(|stem| !stem.is_empty())
}

/// The badge's right-hand line, from a seller's market.
///
/// # Why this is one function and not two
///
/// BOTH badge responses read it — the SVG at `/badge/{handle}.svg` and the shields.io endpoint
/// JSON at `/badge/{handle}.json` — and the row that added the second names the control exactly:
/// *the JSON must carry the same number as the SVG for the same handle.* Two derivations would
/// agree on the day they were written and diverge on the first edit to either, and the divergence
/// is the worst shape a defect can take here: each surface looks right on its own while quoting a
/// different price on somebody else's page, where nobody who could notice is looking.
///
/// So the two responses differ in how they are DRAWN and in nothing else.
///
/// `None` is a seller with no live market — a profile that exists and is not selling right now —
/// and it says so rather than quoting a price of zero.
fn badge_status(market: Option<&serde_json::Value>) -> String {
    market.map_or_else(
        || "profile live".to_owned(),
        |value| {
            let minor = |key: &str| value.get(key).and_then(serde_json::Value::as_i64);
            let currency = value
                .get("currency")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("USD");
            match value.get("mode").and_then(serde_json::Value::as_str) {
                Some("buy_now") => minor("floor_minor")
                    .map_or_else(|| "book time".to_owned(), |floor| money(floor, currency)),
                // A fixed price's live price is its hourly list price (spec 037 FR-025).
                Some("fixed_price") => minor("list_price_minor").map_or_else(
                    || "book time".to_owned(),
                    |list| format!("{}/h", money(list, currency)),
                ),
                Some("auction") => minor("minimum_next_bid_minor").map_or_else(
                    || "live auction".to_owned(),
                    |next| format!("bid {}", money(next, currency)),
                ),
                _ => "paused".to_owned(),
            }
        },
    )
}

/// What both sharing lanes need about a seller: their market as JSON, and their profile card.
///
/// Shared so the badge and the OG card can never disagree about whether a seller exists or what
/// they are selling. Two copies of this lookup would drift, and the drift would be invisible —
/// each surface would look right on its own while promising something the other did not.
type SellerLook = (
    Option<serde_json::Value>,
    Option<(
        ever_now_plugin_profiles::store::ProfileRow,
        Vec<ever_now_plugin_profiles::store::LinkRow>,
    )>,
);

async fn look_up_seller(
    state: &AppState,
    handle: &str,
) -> Result<SellerLook, (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;

    let mut tx = sqlx::Acquire::begin(&mut *conn)
        .await
        .map_err(service_unavailable)?;
    let market = ever_now_plugin_auction::service::market_state(
        &mut tx,
        handle,
        OffsetDateTime::now_utc(),
        &ever_now_plugin_auction::engine::AuctionPolicy::defaults(),
    )
    .await
    .map_err(service_unavailable)?;
    tx.commit().await.map_err(service_unavailable)?;
    let profile = ever_now_plugin_profiles::store::profile(&mut conn, handle)
        .await
        .map_err(service_unavailable)?;

    // The same verdict both lanes owe a probe: a name nobody holds unfurls as nothing and badges
    // as nothing. A surface that minted a plausible image for any string would turn this endpoint
    // into a handle-enumeration oracle with a picture attached.
    if market.is_none() && profile.is_none() {
        return Err((StatusCode::NOT_FOUND, "no such seller".to_owned()));
    }
    Ok((market, profile))
}

fn png_response(bytes: Vec<u8>) -> impl IntoResponse {
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "image/png".to_owned()),
            // Ten minutes: a floor or a rank changes, and the next unfurl should follow it —
            // but scrapers hammer, and this render is real CPU.
            (header::CACHE_CONTROL, "public, max-age=600".to_owned()),
        ],
        bytes,
    )
}

/// GET `/og/{name}` — a seller's card.
///
/// # Errors
/// `503` without a database; `404` off the `.png` spelling, for reserved/malformed names, and
/// for handles nobody holds (same verdicts as the HTML route).
pub async fn profile_card(
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<axum::response::Response, (StatusCode, String)> {
    let Some(handle) = png_stem(&name) else {
        return Err((StatusCode::NOT_FOUND, "not a card".to_owned()));
    };
    if !ever_now_core::handle::is_claimable_handle(handle) {
        return Err((StatusCode::NOT_FOUND, "not a seller".to_owned()));
    }
    let (market, profile) = look_up_seller(&state, handle).await?;

    // Phrase the money line from the same JSON the market page renders — one source of truth.
    let price_line = market.as_ref().map_or_else(
        || "Profile live, not selling right now".to_owned(),
        |value| {
            let minor = |key: &str| value.get(key).and_then(serde_json::Value::as_i64);
            let currency = value
                .get("currency")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("USD");
            match value.get("mode").and_then(serde_json::Value::as_str) {
                Some("buy_now") => minor("floor_minor").map_or_else(
                    || "Time for sale now".to_owned(),
                    |floor| format!("Book now from {}", money(floor, currency)),
                ),
                Some("fixed_price") => minor("list_price_minor").map_or_else(
                    || "Time for sale now".to_owned(),
                    |list| format!("Book now at {}/h", money(list, currency)),
                ),
                Some("auction") => minor("minimum_next_bid_minor").map_or_else(
                    || "Live auction on the next slot".to_owned(),
                    |next| format!("Live auction, next bid {}", money(next, currency)),
                ),
                _ => "Paused, but profile and links stay live".to_owned(),
            }
        },
    );

    let (display_name, kind) = profile.as_ref().map_or((None, "human"), |(card, _)| {
        (card.display_name.as_deref(), card.kind.as_str())
    });
    // The second pill (spec 031 FR-010), from the one derivation every surface uses. Pro is not on
    // this card, so it is not asked for.
    let mark = profile.as_ref().and_then(|(card, _)| {
        crate::operated::badges(&card.kind, card.badges, false)
            .into_iter()
            .find_map(|badge| match badge {
                "ops" => Some(CardMark::Operated),
                "automated" => Some(CardMark::Automated),
                _ => None,
            })
    });

    // The seller's picture, read through the storage contract rather than fetched from a URL.
    //
    // A renderer that took a URL would be making a server-side request to an address a seller
    // controls — an SSRF with a PNG-shaped result. Reading the object means the bytes were
    // already sniffed and size-capped when they were stored, so nothing here has to trust them.
    //
    // Every failure is an ABSENT picture rather than a failed card: an unfurl is a scraper's one
    // shot, and a 503 because somebody's avatar object went missing would cost the seller the
    // whole card over the least important thing on it.
    let avatar_bytes = match (state.storage.as_ref(), profile.as_ref()) {
        (Some(store), Some((card, _))) => match card.avatar_key.as_deref() {
            Some(key) => match ever_now_storage_api::ObjectKey::new(key) {
                Ok(key) => store.get(&key).await.ok(),
                Err(_) => None,
            },
            None => None,
        },
        _ => None,
    };
    let bytes = render_profile_card(&ProfileCard {
        host: &card_host(&state),
        handle,
        display_name,
        kind,
        mark,
        price_line: &price_line,
        avatar: avatar_bytes.as_ref().map(|object| CardImage {
            bytes: &object.bytes,
            content_type: object.kind.content_type(),
        }),
    })
    .map_err(service_unavailable)?;
    Ok(png_response(bytes).into_response())
}

/// Which of a tag's three boards its card draws: the one the shared page shows.
#[derive(Debug, serde::Deserialize)]
pub struct TagCardQuery {
    /// Humans when absent, as on the page.
    #[serde(default = "default_market")]
    market: Market,
}

/// How many claims a card says its board holds. People's is the board a bare tag page shows, so only
/// the other two are named.
fn tag_claims_line(size: i64, market: Market) -> String {
    let claims = if size == 1 { "claim" } else { "claims" };
    let board = match market {
        Market::Human => "board",
        Market::Agent => "Agents board",
        Market::Team => "Teams board",
    };
    format!("{size} {claims} on today's {board}")
}

/// GET `/og/tag/{name}` — a tag board's card. The unclaimed-tag verdict mirrors the HTML board:
/// no claims today and none ever means nothing to unfurl.
///
/// A tag page exists when any of its three boards holds a claim, so a board without one gives way to
/// the next that has some: a page that answers always has a picture.
///
/// # Errors
/// `503` without a database; `400` for a market that is none of the three; `404` off the `.png`
/// spelling or for a tag nobody claimed today.
pub async fn tag_card(
    State(state): State<AppState>,
    Path(name): Path<String>,
    Query(TagCardQuery { market: asked }): Query<TagCardQuery>,
) -> Result<axum::response::Response, (StatusCode, String)> {
    let Some(slug) = png_stem(&name) else {
        return Err((StatusCode::NOT_FOUND, "not a card".to_owned()));
    };
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let day = ever_now_plugin_ranks::day_of(OffsetDateTime::now_utc());
    let mut shown = asked;
    let mut rows = Vec::new();
    for market in [asked, Market::Human, Market::Agent, Market::Team] {
        shown = market;
        rows = ever_now_plugin_ranks::board(&mut conn, slug, "", market.column_value(), day, 3)
            .await
            .map_err(service_unavailable)?;
        if !rows.is_empty() {
            break;
        }
    }
    if rows.is_empty() {
        return Err((StatusCode::NOT_FOUND, "no board today".to_owned()));
    }
    let size = ever_now_plugin_ranks::board_size(&mut conn, slug, "", shown.column_value(), day)
        .await
        .map_err(service_unavailable)?;

    let claims_line = tag_claims_line(size, shown);
    let top: Vec<(String, String)> = rows
        .into_iter()
        .map(|row| (row.seller, money(row.paid_minor, &row.currency)))
        .collect();
    let bytes = render_tag_card(&TagCard {
        host: &card_host(&state),
        tag: slug,
        claims_line: &claims_line,
        top: &top,
    })
    .map_err(service_unavailable)?;
    Ok(png_response(bytes).into_response())
}

/// GET `/og/market.png` — what the HOME page and the prose pages unfurl as.
///
/// # The gap this closes
///
/// A seller's profile and a tag board each had a card. The home page had none, and neither did the
/// manifesto, the pricing page, or anything else a stranger is shown first — so the most shared URL
/// in the product arrived in Slack, iMessage and every timeline as a bare link. The pages built to
/// be shared BY sellers were covered; the pages that explain the product to someone who has never
/// seen it were not.
///
/// # Every market, because the home page shows every board
///
/// The unscoped home board renders humans, agents and teams one after the other (D54 keeps them
/// ranked separately and never mixed, and does not say a page may show only one; D118 made them
/// three). So the card's three rows are the top of each board interleaved by what was paid, and
/// its counters are the boards summed — the same arithmetic the page's own counter strip does. A
/// card that showed only humans would be a quietly different product from the page it links to.
///
/// # An empty market still gets a card
///
/// Unlike [`tag_card`], which 404s when a tag has no board today, this renders with no rows. A tag
/// with no claims is a page nobody should be sharing; the home page on a quiet day is still the
/// home page, and refusing here would leave it with no unfurl on exactly the day somebody first
/// links to it.
///
/// # The path is a literal, and takes no parameter
///
/// Its siblings are `/og/{name}` and `/og/tag/{name}`, which extract a handle or a slug. This one
/// names a single card, so the router pins the whole spelling and there is nothing to extract —
/// asking for a `Path<String>` here is a 500 at request time. Any other spelling
/// (`/og/market.svg`, say) falls through to `/og/{name}`, where
/// `png_stem` refuses it: the 404 is still there, one route over.
///
/// # Errors
/// `503` without a database.
pub async fn market_card(
    State(state): State<AppState>,
) -> Result<axum::response::Response, (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let day = ever_now_plugin_ranks::day_of(OffsetDateTime::now_utc());

    let mut rows = Vec::new();
    let mut claims = 0_i64;
    let mut paid_minor = 0_i64;
    let mut currency = "USD".to_owned();
    for market in ever_now_plugin_ranks::MARKETS {
        rows.extend(
            ever_now_plugin_ranks::global_board(&mut conn, "", market, day, 3)
                .await
                .map_err(service_unavailable)?,
        );
        let totals = ever_now_plugin_ranks::board_totals(&mut conn, "", market, day)
            .await
            .map_err(service_unavailable)?;
        claims += totals.claims;
        paid_minor += totals.paid_minor;
    }
    // Interleaved by what was paid, which is the ordering every board is ranked by — so the three
    // names on the card are the three who paid most to be seen today, whichever market they are in.
    rows.sort_by_key(|row| core::cmp::Reverse(row.paid_minor));
    if let Some(row) = rows.first() {
        currency.clone_from(&row.currency);
    }
    let top: Vec<(String, String)> = rows
        .into_iter()
        .take(3)
        .map(|row| (row.seller, money(row.paid_minor, &row.currency)))
        .collect();

    let claims_line = if claims == 0 {
        "Open for claims. The board resets at midnight UTC".to_owned()
    } else {
        let word = if claims == 1 { "claim" } else { "claims" };
        format!(
            "{claims} {word} today · {} paid for rank",
            money(paid_minor, &currency)
        )
    };
    let bytes =
        ever_now_plugin_share::card::render_market_card(&ever_now_plugin_share::card::MarketCard {
            host: &card_host(&state),
            // The page's own headline, not a second one written for the card. Two sentences for
            // one product is how a landing page and its unfurl drift into describing different
            // things.
            headline: "Buy anyone's time.",
            claims_line: &claims_line,
            top: &top,
        })
        .map_err(service_unavailable)?;
    Ok(png_response(bytes).into_response())
}

/// GET `/badge/{name}.svg` — the no-JS "Ever Now me" badge a seller pastes on their own site.
///
/// SVG rather than PNG, and that is the point: the seller embeds it with a plain `<img>`, so it
/// runs no script, reads nothing about the page hosting it, and survives a content-security policy
/// that forbids third-party scripts. An embed widget could do none of those things.
///
/// The status line is phrased from the SAME market JSON the OG card and the market page use, so
/// three surfaces cannot promise three different prices. It is shorter here because the badge is
/// twenty pixels tall — the renderer clamps rather than smears, but a line written for a card
/// would arrive already cut.
///
/// # Errors
/// `503` without a database; `404` off the `.svg` spelling, for reserved or malformed names, and
/// for handles nobody holds — the same verdicts the card and the HTML route give, because a badge
/// that rendered for any string would be a handle-enumeration oracle with a picture attached.
pub async fn seller_badge(
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<axum::response::Response, (StatusCode, String)> {
    // The EXTENSION picks the representation. Neither is a fallback for the other: a request for
    // `/badge/alice` with no extension is not a badge, and answering it with one would leave an
    // author's typo rendering for months without anybody learning the URL was wrong.
    let (handle, as_json) = match (svg_stem(&name), json_stem(&name)) {
        (Some(handle), _) => (handle, false),
        (_, Some(handle)) => (handle, true),
        _ => return Err((StatusCode::NOT_FOUND, "not a badge".to_owned())),
    };
    if !ever_now_core::handle::is_claimable_handle(handle) {
        return Err((StatusCode::NOT_FOUND, "not a seller".to_owned()));
    }
    let (market, _profile) = look_up_seller(&state, handle).await?;

    let status = badge_status(market.as_ref());
    let badge = Badge {
        handle,
        status: &status,
    };

    // Five minutes on both, half the card's ten. A badge sits on a page a visitor is reading now
    // and claims a live price; the card is fetched once by a scraper and cached by them for far
    // longer than either of us controls. The SAME number on both, because a badge cached longer on
    // one surface than the other quotes a staler price on that one, for no reason a reader could
    // discover.
    let cache = (header::CACHE_CONTROL, "public, max-age=300".to_owned());

    if as_json {
        return Ok((
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json".to_owned()), cache],
            axum::Json(shields_badge(&badge)),
        )
            .into_response());
    }

    Ok((
        StatusCode::OK,
        [
            (
                header::CONTENT_TYPE,
                "image/svg+xml; charset=utf-8".to_owned(),
            ),
            cache,
        ],
        render_badge(&badge),
    )
        .into_response())
}

/// What a share panel asks for: the QR, and the URL it encodes.
#[derive(Debug, serde::Deserialize)]
pub struct QrQuery {
    /// A root-relative path on THIS deployment — `/maya`, `/tag/rust`. Never a whole URL.
    pub path: String,
}

/// GET `/v1/share/qr?path=/@maya` — a self-contained QR SVG for a page on this deployment.
///
/// # Why the caller hands in a PATH and not a URL
///
/// This route is public and its answer is served from the market's own origin, so a `?url=`
/// parameter would be a QR-code generator for any destination on earth, hosted by us. The phishing
/// shape writes itself: a code that looks like it came from Ever Now, scanned off a screen where
/// nobody can read the destination, pointing anywhere. A path is composed against
/// `state.web_url` here, so every code this route has ever produced points at this deployment —
/// which is also the only thing a share panel wants.
///
/// The same rule `siteUrl` applies in the web app: not root-relative, refused. `//evil.test` is
/// refused too, because a protocol-relative URL is not a path however much it looks like one.
///
/// # Errors
/// `422` for a path that is not root-relative, or a payload no QR version can hold.
pub async fn share_qr(
    State(state): State<AppState>,
    Query(query): Query<QrQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let path = query.path.trim();
    if !path.starts_with('/') || path.starts_with("//") {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "path must be root-relative on this site".to_owned(),
        ));
    }
    let url = format!("{}{path}", state.web_url);
    let rendered = ever_now_plugin_share::qr::render_qr_svg(&url)
        .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;
    Ok(Json(serde_json::json!({
        "url": url,
        "svg": rendered.svg,
        "modules": rendered.modules,
    })))
}

/// GET `/v1/profiles/{handle}/share-kit` — every way to hand somebody this seller's page.
///
/// The share panel on the seller's page renders exactly this value and the MCP tool
/// `get_share_kit` returns it, so a person and an agent passing a page on
/// are offered the same links. The composing is the share plugin's (`kit::compose`); this handler
/// only establishes the two facts the plugin cannot know.
///
/// # Errors
/// `404` for a reserved or malformed name and for a name nobody holds — the badge's own verdict,
/// through [`look_up_seller`], because a plausible kit for any string would be handle enumeration
/// with links attached; `503` without a database.
pub async fn share_kit(
    State(state): State<AppState>,
    Path(handle): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    if !ever_now_core::handle::is_claimable_handle(&handle) {
        return Err((StatusCode::NOT_FOUND, "not a seller".to_owned()));
    }
    look_up_seller(&state, &handle).await?;

    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    // The moment card is offered only where its own route would answer, asked through the SAME
    // query that route draws from — a kit that offered a download the card route then refused
    // would be a dead link on the one surface whose job is getting a page passed on.
    let has_settled_sale = latest_settled_sale(&mut conn, &handle)
        .await
        .map_err(service_unavailable)?
        .is_some();

    let kit = ever_now_plugin_share::kit::compose(&state.web_url, &handle, has_settled_sale);
    serde_json::to_value(kit)
        .map(Json)
        .map_err(service_unavailable)
}

/// A seller's most recent settled, unrefunded sale: `(amount_minor, currency, seconds)`.
///
/// One query behind two surfaces: the moment card is drawn from it, and the share kit asks it
/// whether that card exists. `amount_minor` is the bid — never `charged_minor`, which carries the
/// buyer's fee — so a card advertising a seller's price does not quietly include the platform's
/// cut. A trial's fee is no price of time (D124), so a trial is never the sale a card shows. Of hours
/// paid out as they are used, the seconds are the hours the amount bought, whatever was used so far.
async fn latest_settled_sale(
    conn: &mut sqlx::PgConnection,
    handle: &str,
) -> Result<Option<(i64, String, i64)>, sqlx::Error> {
    let row = sqlx::query(
        "SELECT s.amount_minor, s.currency,
                COALESCE(p.minutes_total * 60, EXTRACT(EPOCH FROM (s.end_at - s.start_at)))::bigint
                    AS seconds
           FROM p_auction.slot s LEFT JOIN p_auction.pool p ON p.slot_id = s.id
          WHERE s.seller = $1
            AND s.settled_at IS NOT NULL
            AND s.release_state <> 'refunded'
            AND s.trial_application_id IS NULL
          ORDER BY s.settled_at DESC
          LIMIT 1",
    )
    .bind(handle)
    .fetch_optional(&mut *conn)
    .await?;
    row.map(|row| {
        Ok((
            row.try_get("amount_minor")?,
            row.try_get("currency")?,
            row.try_get("seconds")?,
        ))
    })
    .transpose()
}

/// The host an unfurl card prints, from the origin this deployment actually serves.
///
/// Every card names the market's own origin, on every environment: the card is the single
/// most-seen artefact of a shared Ever Now link, and an address on another domain would point the
/// world away from the market. The scheme is dropped because an address
/// line on a picture is read, not clicked.
fn card_host(state: &AppState) -> String {
    state
        .web_url
        .split_once("://")
        .map_or_else(|| state.web_url.clone(), |(_, rest)| rest.to_owned())
        .trim_end_matches('/')
        .to_owned()
}

/// GET `/og/moment/{handle}.png` — the card a seller posts, drawn only from money that settled.
///
/// # Why this can 404 on a seller who plainly exists
///
/// A moment card states a fact about money in a picture that outlives the page it came from, on a
/// network where nobody can check it. So it is offered only where the fact is settled: the seller
/// must have a slot with `settled_at IS NOT NULL` and a `release_state` that is not `refunded` —
/// the same population `/v1/stats` counts as delivered. A seller with a sale in flight has no
/// moment yet, and answering `404` is the honest version of that.
///
/// The amount is what the SELLER was paid, never the buyer's charge: a card advertising somebody's
/// fee must not quietly include the platform's cut.
///
/// # Errors
/// `503` without a database; `404` off the `.png` spelling, for a name nobody holds, and for a
/// seller with nothing settled.
pub async fn moment_card(
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<axum::response::Response, (StatusCode, String)> {
    let Some(handle) = png_stem(&name) else {
        return Err((StatusCode::NOT_FOUND, "not a card".to_owned()));
    };
    if !ever_now_core::handle::is_claimable_handle(handle) {
        return Err((StatusCode::NOT_FOUND, "not a seller".to_owned()));
    }
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;

    // The most recent SETTLED, unrefunded sale — the same query the share kit asks before it
    // offers this card, so the kit never links a card this route refuses.
    let Some((amount_minor, currency, seconds)) = latest_settled_sale(&mut conn, handle)
        .await
        .map_err(service_unavailable)?
    else {
        return Err((
            StatusCode::NOT_FOUND,
            "no settled sale to make a card from".to_owned(),
        ));
    };

    let minutes = (seconds / 60).max(1);
    let block = if minutes % 60 == 0 && minutes >= 60 {
        let hours = minutes / 60;
        format!("a {hours}-hour block")
    } else {
        format!("a {minutes}-minute block")
    };

    // The profile is read for a NAME and nothing else — deliberately not through
    // `look_up_seller`, which 404s a seller with neither a live market nor a card. A settled slot
    // already proves this seller exists and sold; whether they are selling *today* is a different
    // question and not one a card about last week should be asked. A seller who sold once and
    // paused would otherwise lose the only artefact they had to show for it.
    let profile = ever_now_plugin_profiles::store::profile(&mut conn, handle)
        .await
        .map_err(service_unavailable)?;
    let display_name = profile
        .as_ref()
        .and_then(|(card, _)| card.display_name.as_deref());

    let bytes = render_moment_card(&MomentCard {
        host: &card_host(&state),
        handle,
        display_name,
        moment: Moment::Sold {
            amount: &money(amount_minor, &currency),
            block: &block,
        },
    })
    .map_err(service_unavailable)?;
    Ok(png_response(bytes).into_response())
}

/// GET `/og/moment/{handle}/tag.png` — "#1 in rust", where that is true and was paid for.
///
/// # Why this is a settled fact too
///
/// A rank claim IS money that moved: the seller paid for the day, the amount is on the row, and
/// the board discloses it. So unlike the sale card there is no settlement to wait for — but the
/// *claim* still has to be true, and the one that matters is **#1**. The query asks for the
/// seller's best tag today and refuses unless nobody outpaid them on it, because a card saying
/// "#1" about a second place is the same defect as a card saying money moved when it did not.
///
/// Ties: `>` rather than `>=` on the rival's amount, so two sellers who paid the same both get a
/// card. That is what the board itself shows — a tie is a tie, and the tie-break is only a
/// display order.
///
/// # Errors
/// `503` without a database; `404` off the `.png` spelling, for a malformed name, and for a
/// seller who is not top of any tag today.
pub async fn moment_tag_card(
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<axum::response::Response, (StatusCode, String)> {
    // No `png_stem` here, unlike the three cards whose suffix rides on the handle: these two put
    // `.png` in the ROUTE (`/og/moment/{name}/tag.png`), so axum refuses the unsuffixed spelling
    // before the handler runs and the parameter is the bare handle.
    let handle = name.as_str();
    if !ever_now_core::handle::is_claimable_handle(handle) {
        return Err((StatusCode::NOT_FOUND, "not a seller".to_owned()));
    }
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;

    // The seller's biggest claim today, and only if nobody on that tag paid more. One statement so
    // the two facts cannot be read a moment apart and disagree.
    let row = sqlx::query(
        "SELECT mine.tag, mine.amount_minor, mine.currency
           FROM p_ranks.claim AS mine
          WHERE mine.seller = $1
            AND mine.day = CURRENT_DATE
            AND NOT EXISTS (
              SELECT 1 FROM p_ranks.claim AS rival
               WHERE rival.tag = mine.tag
                 AND rival.day = mine.day
                 AND rival.market = mine.market
                 AND rival.locale = mine.locale
                 AND rival.amount_minor > mine.amount_minor)
          ORDER BY mine.amount_minor DESC
          LIMIT 1",
    )
    .bind(handle)
    .fetch_optional(&mut *conn)
    .await
    .map_err(service_unavailable)?;

    let Some(row) = row else {
        return Err((StatusCode::NOT_FOUND, "not top of a tag today".to_owned()));
    };
    let tag: String = row.try_get("tag").map_err(service_unavailable)?;
    let amount_minor: i64 = row.try_get("amount_minor").map_err(service_unavailable)?;
    let currency: String = row.try_get("currency").map_err(service_unavailable)?;

    let profile = ever_now_plugin_profiles::store::profile(&mut conn, handle)
        .await
        .map_err(service_unavailable)?;
    let bytes = render_moment_card(&MomentCard {
        host: &card_host(&state),
        handle,
        display_name: profile
            .as_ref()
            .and_then(|(card, _)| card.display_name.as_deref()),
        moment: Moment::TopOfTag {
            tag: &tag,
            paid: &money(amount_minor, &currency),
        },
    })
    .map_err(service_unavailable)?;
    Ok(png_response(bytes).into_response())
}

/// GET `/og/moment/{handle}/rate.png` — "somebody paid more than the last person did".
///
/// # Why this needs TWO settled sales and a strict rise
///
/// On Ever Now a public rate is the last amount somebody paid, so "my rate rose" is a claim about two
/// facts, not one: the latest settled sale, and the one before it. Both must have settled and
/// neither may have been refunded — a rise measured against a sale that came back is a rise that
/// did not happen.
///
/// Strictly greater, because "rose" is the word on the card. Equal is not a rise and the card does
/// not get to round.
///
/// # Errors
/// `503` without a database; `404` off the `.png` spelling, for a malformed name, for a seller
/// with fewer than two settled sales, and for a rate that did not rise.
pub async fn moment_rate_card(
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<axum::response::Response, (StatusCode, String)> {
    // Same as the tag card above: `.png` is in the route, so the parameter is the bare handle.
    let handle = name.as_str();
    if !ever_now_core::handle::is_claimable_handle(handle) {
        return Err((StatusCode::NOT_FOUND, "not a seller".to_owned()));
    }
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;

    let rows = sqlx::query(
        "SELECT amount_minor, currency
           FROM p_auction.slot
          WHERE seller = $1
            AND settled_at IS NOT NULL
            AND release_state <> 'refunded'
            AND trial_application_id IS NULL
          ORDER BY settled_at DESC
          LIMIT 2",
    )
    .bind(handle)
    .fetch_all(&mut *conn)
    .await
    .map_err(service_unavailable)?;

    if rows.len() < 2 {
        return Err((
            StatusCode::NOT_FOUND,
            "not two settled sales to compare".to_owned(),
        ));
    }
    let to_minor: i64 = rows[0]
        .try_get("amount_minor")
        .map_err(service_unavailable)?;
    let from_minor: i64 = rows[1]
        .try_get("amount_minor")
        .map_err(service_unavailable)?;
    let currency: String = rows[0].try_get("currency").map_err(service_unavailable)?;
    if to_minor <= from_minor {
        return Err((StatusCode::NOT_FOUND, "the rate did not rise".to_owned()));
    }

    let profile = ever_now_plugin_profiles::store::profile(&mut conn, handle)
        .await
        .map_err(service_unavailable)?;
    let bytes = render_moment_card(&MomentCard {
        host: &card_host(&state),
        handle,
        display_name: profile
            .as_ref()
            .and_then(|(card, _)| card.display_name.as_deref()),
        moment: Moment::RateRose {
            from: &money(from_minor, &currency),
            to: &money(to_minor, &currency),
        },
    })
    .map_err(service_unavailable)?;
    Ok(png_response(bytes).into_response())
}

#[cfg(test)]
mod tests {
    use super::money;

    /// The card's figures must read the way the page's do.
    ///
    /// `Intl.NumberFormat` groups on the web, so a board rendered `$3,057.63` while the card OF
    /// that board rendered `$3057.63` — sitting next to each other in an unfurl. Every boundary is
    /// here because grouping is written by hand: the first group, the exact multiple, the digit
    /// that starts a new group, and the sub-thousand case that must gain no comma at all.
    #[test]
    fn card_money_groups_the_way_the_page_does() {
        assert_eq!(money(0, "USD"), "$0.00");
        assert_eq!(
            money(500, "USD"),
            "$5.00",
            "a sub-thousand figure gains no separator"
        );
        assert_eq!(
            money(99_999, "USD"),
            "$999.99",
            "still three digits, still no separator"
        );
        assert_eq!(money(100_000, "USD"), "$1,000.00", "the first separator");
        assert_eq!(
            money(305_763, "USD"),
            "$3,057.63",
            "the figure the home board shows"
        );
        assert_eq!(money(99_999_999, "USD"), "$999,999.99");
        assert_eq!(money(100_000_000, "USD"), "$1,000,000.00", "two separators");
        assert_eq!(
            money(-305_763, "USD"),
            "-$3,057.63",
            "the sign stays outside the grouping"
        );
    }

    /// A currency that is not the launch one keeps its suffix and its grouping.
    ///
    /// The suffix form exists because a symbol is not a currency: rendering `€` for EUR and `$`
    /// for everything else is how a card ends up claiming the wrong money.
    #[test]
    fn a_foreign_currency_is_named_rather_than_symbolised() {
        assert_eq!(money(305_763, "EUR"), "3,057.63 EUR");
        assert_eq!(money(-500, "JPY"), "-5.00 JPY");
    }
}
