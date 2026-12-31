// SPDX-License-Identifier: Apache-2.0
//! `GET /v1/search` — the bounded public lookup (spec 022 US1, **OG022-01's disabled state**).
//!
//! # What this is, and what it is deliberately not
//!
//! Spec 022's search is a versioned privacy-filtered projection with ranking, tombstones, opaque
//! cursors and generations. **None of that is here**, and its absence is not a shortfall: OG022-01
//! is an unresolved gate, and the spec names what ships while it is shut —
//!
//! > *"bounded public exact/prefix fallback; no raw-query retention"*
//!
//! — and FR014 calls for the same thing when the real index is down: *"a bounded canonical
//! fallback … never an unbounded query"*.
//!
//! The fallback finds the names of humans and agents, their
//! handles and tags, with autocomplete. A name matches anywhere in it, not only from
//! the start, and a tag brings the sellers ranked on it today. It is still a fallback rather than
//! the gated search, because it still has **no ranking to prejudice** the decision the gate is
//! about. The order is one a reader can predict from the query alone:
//!
//! 1. sellers whose handle (or display name) IS the query;
//! 2. then whose handle starts with it, then whose display name does;
//! 3. then whose handle or display name contains it (queries of [`CONTAINS_MIN`] characters or
//!    more: shorter text is inside most names, and the prefix pass already answers it);
//! 4. then sellers ranked today on a matching tag, in the order of the tags below and, on each
//!    tag, in its board's own paid order, which is the order the board itself discloses (D48);
//!
//! alphabetical within each group (byte order, the order of the `COLLATE "C"` indexes below: by
//! handle, and by display name among display-name prefix matches), so the same query against the
//! same data returns the same list, every time, for everyone. Tags order the same way: exact, then
//! prefix, then contains, alphabetical within each.
//!
//! # No raw-query retention, and that is structural
//!
//! Nothing here writes `q` anywhere. Not to a table — FR015 forbids creating one until two gates
//! open — not to a log line, and not into an error message that a log would then carry. The
//! refusals below name the RULE the query broke and never quote the query back, which is the only
//! version of "we do not keep your searches" that survives somebody turning on debug logging. The
//! header's autocomplete asks on every keystroke, which makes this matter more, not less.
//!
//! # Bounded, in the three ways a public query can be unbounded
//!
//! 1. **Length.** Capped at [`MAX_QUERY`]; longer is refused rather than truncated, because a
//!    truncated query answers a question nobody asked.
//! 2. **Wildcards.** `%` and `_` are LIKE metacharacters and a visitor's keyboard has both. They
//!    are escaped, so `%` searches for a percent sign — a query of `%` would otherwise be a table
//!    scan of the whole corpus, offered to anybody, with no credential.
//! 3. **Result count.** `limit` is clamped to 1–[`MAX_RESULTS`] per kind, and every pass reads at
//!    most a bounded number of rows per source, so one request cannot ask this process for
//!    everything.
//!
//! # Fast enough to ask on every keystroke
//!
//! The header's autocomplete calls this with `limit=6`, so it has to answer in well under 100 ms
//! on the 100k-seller corpus. Every pass is index-served: the prefix pass by btrees `COLLATE "C"`
//! (a default-collation btree can serve neither `LIKE 'abc%'` nor a byte-order sort, so the pass
//! reads the first rows of one range and stops), the contains pass by trigram indexes where
//! `pg_trgm` is available (the plugins' `20261021120000` migrations create both), tags by
//! `p_ranks.tag_name` (one row per tag, rather than every claim of every matching tag), and a
//! tag's sellers by the claims' board index. The contains pass runs only when the prefix pass came
//! back short of the limit, which on a real query is the exception. Measured on 100k handles: a
//! prefix pass under a millisecond of execution, a contains pass about ten; the pattern decides
//! the plan, so the two name passes are planned for the pattern they carry (`persistent(false)`)
//! rather than from a cached generic plan that cannot see it.
//!
//! # The other route in this file, and why it is here
//!
//! [`published_profiles`] is the exact opposite shape — an ENUMERATION of the whole indexable
//! corpus, which is the thing this lookup refuses to be. It lives beside the lookup because it
//! reuses the lookup's eligibility rule (profile card OR live listing, not retired) and the two
//! must not drift apart: a handle findable by name and missing from the sitemap, or the reverse,
//! is a contradiction a reader would only notice by comparing two files. Keeping them in one file
//! makes the pair visible; keeping them as two functions keeps them separately rulable, which
//! [`published_profiles`]' own doc explains at length.

use std::collections::{HashMap, HashSet};

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use serde::Deserialize;
use sqlx::Row as _;

use crate::AppState;

fn service_unavailable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// The longest query this lookup will consider.
///
/// A handle caps at 30 characters and a tag is shorter, so 64 is roomy for anything that could
/// match and short enough that the pattern is cheap. Longer is REFUSED, not trimmed: a trimmed
/// query silently answers a different question, and the visitor has no way to tell.
const MAX_QUERY: usize = 64;

/// The most results of each kind one request may ask for, and what it gets when it does not ask.
const MAX_RESULTS: i64 = 25;

/// The shortest query the CONTAINS pass runs for.
///
/// Three, because that is a trigram: the shortest text a trigram index can find inside a name
/// without reading every name. One or two letters are inside most names anyway, so the answer to
/// them is the prefix pass's, which is both the useful one and the cheap one.
const CONTAINS_MIN: usize = 3;

/// How many rows past the page each source may contribute to a pass: room for retired handles
/// (dropped after the read) and for the prefix pass's own rows, which the contains pass sees again.
const PASS_SLACK: i64 = 25;

/// What a visitor asks.
#[derive(Debug, Deserialize)]
pub struct SearchQuery {
    /// The text to match. Required; a search page with no query is the page's business, not this
    /// route's, and answering an empty query with the whole corpus is the unbounded read the
    /// disabled state exists to refuse.
    pub q: String,
    /// How many of each kind, 1–25; 25 when omitted. The header's autocomplete asks for 6.
    #[serde(default)]
    pub limit: Option<i64>,
}

/// `q` with LIKE's two metacharacters neutralised, for use with `ESCAPE '\'`.
///
/// `%` and `_` are wildcards in `LIKE` and ordinary characters on a keyboard. Unescaped, a query
/// of `%` matches every row in the table — an unauthenticated full scan, which is precisely the
/// unbounded query this route is the bounded alternative to. The backslash itself is escaped first,
/// or `\%` typed by a visitor would smuggle one through.
fn escape_like(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// One matched seller, as the public projection already publishes them.
#[derive(Debug, Clone, serde::Serialize)]
struct Seller {
    handle: String,
    display_name: Option<String>,
    tagline: Option<String>,
    /// The human/agent disclosure travels with every projection of a seller, including this one.
    /// A result list that omitted it would be the one surface where a buyer cannot tell.
    kind: String,
    /// The matching tags this seller holds rank on today (unscoped boards), in the order of the
    /// response's `tags`. Empty for a seller found by name alone who holds none of them.
    tags: Vec<String>,
}

fn seller_from_row(row: &sqlx::postgres::PgRow) -> Result<Seller, (StatusCode, String)> {
    Ok(Seller {
        handle: row.try_get("handle").map_err(service_unavailable)?,
        display_name: row.try_get("display_name").map_err(service_unavailable)?,
        tagline: row.try_get("tagline").map_err(service_unavailable)?,
        kind: row.try_get("kind").map_err(service_unavailable)?,
        tags: Vec::new(),
    })
}

/// The card fields and the eligibility rule, shared by every seller pass: a handle with a profile
/// card or a live listing, and not retired. The `candidate` CTE is the caller's.
///
/// A macro for the reason `published_eligible!` is one: sqlx takes `&'static str`, and `concat!`
/// keeps every statement a literal.
///
/// 🔒 A RETIRED handle is excluded. Its profile row survives (the no-removal rule covers data), and
/// the name answers 410, so a result pointing at it would be a search that advertises a page it
/// knows is gone. The card's fields come through a `LEFT JOIN`, so a listing-only seller still
/// matches by handle and still carries a kind: `p_profiles.profile.kind` defaults to 'human', and
/// its absence must not read as an agent.
///
/// 🔒 A seller their workspace DEACTIVATED is excluded too (spec 034 US9.2): the profile answers `404`,
/// so a result would point at a page that is not there. Reactivating brings the result back.
macro_rules! seller_projection {
    () => {
        " SELECT c.handle,
                 p.display_name,
                 p.tagline,
                 COALESCE(p.kind, 'human') AS kind
            FROM candidate c
            LEFT JOIN p_profiles.profile p ON p.handle = c.handle
            LEFT JOIN handle_retirement r ON r.handle = c.handle
           WHERE r.handle IS NULL
             AND NOT EXISTS (SELECT 1 FROM account d
                              WHERE d.handle = c.handle AND d.deactivated_at IS NOT NULL)"
    };
}

/// GET `/v1/search?q=…&limit=…`: sellers and tags whose name matches, and the sellers ranked today
/// on a matching tag.
///
/// The candidate set for a seller is every handle that IS a seller here: one with a profile card,
/// and one with a live listing and no card yet. Those are two tables and the second is the easy
/// one to forget: a seller who claimed a handle and put a block up for sale has a market
/// page, appears on the boards, and takes money, and if this read only looked at
/// `p_profiles.profile` they would be the one person on Ever Now nobody can find by name. A seller
/// reached through a tag passes the same rule.
///
/// # Errors
/// `422` for an empty query or one over [`MAX_QUERY`]; `503` without a database.
#[allow(
    clippy::too_many_lines,
    reason = "four passes over one connection, read top to bottom in the order the results rank"
)]
pub async fn search(
    State(state): State<AppState>,
    Query(query): Query<SearchQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let needle = query.q.trim().to_lowercase();
    if needle.is_empty() {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "give me something to look for: this lookup does not list the whole market".to_owned(),
        ));
    }
    if needle.chars().count() > MAX_QUERY {
        // The rule, not the query. Quoting it back would put a visitor's text into an error body
        // that a log somewhere would keep, which is the retention this route promises it has not.
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            format!(
                "that is longer than {MAX_QUERY} characters, which is longer than any name here"
            ),
        ));
    }
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;

    let limit = query.limit.unwrap_or(MAX_RESULTS).clamp(1, MAX_RESULTS);
    let page = usize::try_from(limit).unwrap_or(usize::MAX);
    let escaped = escape_like(&needle);
    let prefix = format!("{escaped}%");
    let contains = (needle.chars().count() >= CONTAINS_MIN).then(|| format!("%{escaped}%"));
    let today = ever_now_plugin_ranks::day_of(time::OffsetDateTime::now_utc());

    // ── Tags, across every day rather than today's board. A tag that carried ranks last week still
    // exists and still has a page; scoping this to today would tell a visitor their own tag is
    // gone because nobody has bought rank on it since midnight. Read from the name registry, one
    // row per tag (see the ranks plugin's `tag_name` migration).
    let mut tags: Vec<String> = sqlx::query_scalar(
        "SELECT tag FROM p_ranks.tag_name
          WHERE tag COLLATE \"C\" LIKE $1 ESCAPE '\\'
          ORDER BY (tag = $2) DESC, tag COLLATE \"C\" ASC
          LIMIT $3",
    )
    .persistent(false)
    .bind(&prefix)
    .bind(&needle)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await
    .map_err(service_unavailable)?;
    if let Some(contains) = contains.as_ref().filter(|_| tags.len() < page) {
        let more: Vec<String> = sqlx::query_scalar(
            "SELECT tag FROM p_ranks.tag_name
              WHERE tag LIKE $1 ESCAPE '\\' AND tag COLLATE \"C\" NOT LIKE $2 ESCAPE '\\'
              ORDER BY tag COLLATE \"C\" ASC
              LIMIT $3",
        )
        .persistent(false)
        .bind(contains)
        .bind(&prefix)
        .bind(limit - i64::try_from(tags.len()).unwrap_or(0))
        .fetch_all(&mut *conn)
        .await
        .map_err(service_unavailable)?;
        tags.extend(more);
    }
    // Ranks held today on each tag's unscoped boards, every market: the count `/tag/{tag}` lists.
    // The markets are NAMED, here and in the holders read below, so `claim_board` (tag, locale,
    // market, day) serves each market's one day rather than every day the tag has carried a rank.
    // They are the ranks plugin's three (`ever_now_plugin_ranks::MARKETS`, D118).
    let claims_today: HashMap<String, i64> = sqlx::query(
        "SELECT tag, COUNT(*)::bigint AS claims
           FROM p_ranks.claim
          WHERE tag = ANY($1) AND locale = '' AND market IN ('human', 'agent', 'team')
            AND day = $2
          GROUP BY tag",
    )
    .bind(&tags)
    .bind(today)
    .fetch_all(&mut *conn)
    .await
    .map_err(service_unavailable)?
    .iter()
    .map(|row| Ok((row.try_get("tag")?, row.try_get("claims")?)))
    .collect::<Result<_, sqlx::Error>>()
    .map_err(service_unavailable)?;

    // ── Sellers by name: exact, then prefix. Each source reads the first rows of one ordered index
    // range; the union is ranked and cut once: exact, then handle prefix (by handle), then display
    // name prefix (by name, then handle).
    let cap = limit.saturating_add(PASS_SLACK);
    let mut sellers: Vec<Seller> = sqlx::query(concat!(
        "WITH candidate AS (
             SELECT handle FROM p_profiles.profile
              WHERE handle = $1 OR lower(display_name) COLLATE \"C\" = $1
             UNION
             SELECT seller FROM p_auction.listing WHERE seller = $1
             UNION
             (SELECT handle FROM p_profiles.profile
               WHERE handle COLLATE \"C\" LIKE $2 ESCAPE '\\'
               ORDER BY handle COLLATE \"C\" LIMIT $3)
             UNION
             (SELECT handle FROM p_profiles.profile
               WHERE lower(display_name) COLLATE \"C\" LIKE $2 ESCAPE '\\'
               ORDER BY lower(display_name) COLLATE \"C\", handle COLLATE \"C\" LIMIT $3)
             UNION
             (SELECT seller FROM p_auction.listing
               WHERE seller COLLATE \"C\" LIKE $2 ESCAPE '\\'
               ORDER BY seller COLLATE \"C\" LIMIT $3)
         )",
        seller_projection!(),
        " ORDER BY CASE WHEN c.handle = $1 OR lower(p.display_name) = $1 THEN 0
                        WHEN c.handle COLLATE \"C\" LIKE $2 ESCAPE '\\' THEN 1
                        ELSE 2 END,
                   CASE WHEN c.handle COLLATE \"C\" LIKE $2 ESCAPE '\\' THEN c.handle
                        ELSE lower(p.display_name) END COLLATE \"C\",
                   c.handle COLLATE \"C\"
          LIMIT $4"
    ))
    .persistent(false)
    .bind(&needle)
    .bind(&prefix)
    .bind(cap)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await
    .map_err(service_unavailable)?
    .iter()
    .map(seller_from_row)
    .collect::<Result<_, _>>()?;

    // ── Then contains, only when the prefix pass came back short.
    if let Some(contains) = contains.as_ref().filter(|_| sellers.len() < page) {
        let found: Vec<String> = sellers.iter().map(|s| s.handle.clone()).collect();
        let more: Vec<Seller> = sqlx::query(concat!(
            "WITH candidate AS (
                 (SELECT handle FROM p_profiles.profile WHERE handle LIKE $1 ESCAPE '\\'
                   ORDER BY handle COLLATE \"C\" LIMIT $3)
                 UNION
                 (SELECT handle FROM p_profiles.profile
                   WHERE lower(display_name) LIKE $1 ESCAPE '\\'
                   ORDER BY handle COLLATE \"C\" LIMIT $3)
                 UNION
                 (SELECT seller FROM p_auction.listing WHERE seller LIKE $1 ESCAPE '\\'
                   ORDER BY seller COLLATE \"C\" LIMIT $3)
             )",
            seller_projection!(),
            " AND c.handle <> ALL($2)
             ORDER BY c.handle COLLATE \"C\" ASC
             LIMIT $4"
        ))
        .persistent(false)
        .bind(contains)
        .bind(&found)
        .bind(cap.saturating_add(i64::try_from(found.len()).unwrap_or(0)))
        .bind(limit - i64::try_from(found.len()).unwrap_or(0))
        .fetch_all(&mut *conn)
        .await
        .map_err(service_unavailable)?
        .iter()
        .map(seller_from_row)
        .collect::<Result<_, _>>()?;
        sellers.extend(more);
    }

    // ── Then the sellers ranked today on a matching tag, while there is room: tag by tag in the
    // order above, each tag's sellers in its board's paid order.
    if sellers.len() < page && !tags.is_empty() {
        let holders: Vec<String> = sqlx::query_scalar(
            "SELECT h.seller
               FROM unnest($1::text[]) WITH ORDINALITY AS t(tag, ord)
               CROSS JOIN LATERAL (
                   SELECT c.seller, SUM(c.amount_minor) AS paid
                     FROM p_ranks.claim c
                    WHERE c.tag = t.tag AND c.locale = ''
                      AND c.market IN ('human', 'agent', 'team') AND c.day = $2
                    GROUP BY c.seller
                    ORDER BY paid DESC, c.seller ASC
                    LIMIT $3
               ) h
              ORDER BY t.ord, h.paid DESC, h.seller ASC",
        )
        .bind(&tags)
        .bind(today)
        .bind(cap)
        .fetch_all(&mut *conn)
        .await
        .map_err(service_unavailable)?;
        let listed: HashSet<String> = sellers.iter().map(|s| s.handle.clone()).collect();
        let mut wanted: Vec<String> = Vec::new();
        for holder in holders {
            if !listed.contains(&holder) && !wanted.contains(&holder) {
                wanted.push(holder);
            }
        }
        // The same eligibility as a name match: a card or a live listing, and not retired.
        let mut cards: HashMap<String, Seller> = sqlx::query(concat!(
            "WITH candidate AS (
                 SELECT h.handle FROM unnest($1::text[]) AS h(handle)
                  WHERE EXISTS (SELECT 1 FROM p_profiles.profile p WHERE p.handle = h.handle)
                     OR EXISTS (SELECT 1 FROM p_auction.listing l WHERE l.seller = h.handle)
             )",
            seller_projection!()
        ))
        .bind(&wanted)
        .fetch_all(&mut *conn)
        .await
        .map_err(service_unavailable)?
        .iter()
        .map(|row| seller_from_row(row).map(|seller| (seller.handle.clone(), seller)))
        .collect::<Result<_, _>>()?;
        for handle in wanted {
            if sellers.len() >= page {
                break;
            }
            if let Some(seller) = cards.remove(&handle) {
                sellers.push(seller);
            }
        }
    }

    // ── Which of the matching tags each seller holds today, in the tags' order.
    if !sellers.is_empty() && !tags.is_empty() {
        let handles: Vec<String> = sellers.iter().map(|s| s.handle.clone()).collect();
        let held: HashSet<(String, String)> = sqlx::query(
            "SELECT DISTINCT seller, tag FROM p_ranks.claim
              WHERE seller = ANY($1) AND tag = ANY($2) AND locale = '' AND day = $3",
        )
        .bind(&handles)
        .bind(&tags)
        .bind(today)
        .fetch_all(&mut *conn)
        .await
        .map_err(service_unavailable)?
        .iter()
        .map(|row| Ok((row.try_get("seller")?, row.try_get("tag")?)))
        .collect::<Result<_, sqlx::Error>>()
        .map_err(service_unavailable)?;
        for seller in &mut sellers {
            seller.tags = tags
                .iter()
                .filter(|tag| held.contains(&(seller.handle.clone(), (*tag).clone())))
                .cloned()
                .collect();
        }
    }

    let tags: Vec<serde_json::Value> = tags
        .into_iter()
        .map(|tag| {
            let claims = claims_today.get(&tag).copied().unwrap_or(0);
            serde_json::json!({ "tag": tag, "claims_today": claims })
        })
        .collect();

    Ok(Json(serde_json::json!({
        "query": needle,
        "sellers": sellers,
        "tags": tags,
        "limit": limit,
        // Said in the answer, not only in a doc comment. An integrator building on this needs to
        // know how it matched: that "rust developer" finds nothing is the lookup behaving
        // correctly (it reads names, not descriptions), and without this field it reads as an
        // empty market. No em dash: the search page shows this sentence to a reader.
        "matching": "names only, case-insensitive: exact, then prefix, then contains (3 characters or more), on a seller's handle or display name and on a tag; then the sellers ranked today on a matching tag",
        "bounded": true,
    })))
}

/// How a caller pages through the published handles.
#[derive(Debug, Deserialize)]
pub struct PublishedQuery {
    /// The last handle of the previous page, exclusive. Omitted for the first page.
    #[serde(default)]
    pub after: String,
    /// How many to return. Clamped to 1–10,000 — 018 FR-082's chunk size.
    #[serde(default = "default_published_limit")]
    pub limit: i64,
    /// How many eligible handles to step over first — the chunk address, not a cursor.
    ///
    /// `after` and this answer two different questions and both are kept. `after` is the one with
    /// a guarantee: a caller that holds the previous page's last handle cannot skip or repeat a
    /// row, which is what an integrator walking the corpus wants. But a sitemap chunk has no
    /// previous page to hold — `/sitemap-profiles/7.xml` is a standing address that must resolve
    /// on its own, from a cold edge cache, without fetching the six chunks before it. Walking six
    /// pages to learn one cursor would read 60,000 rows to serve 10,000, and buys nothing: the
    /// walk is recomputed from scratch on every request, so it is no more consistent across
    /// chunks than an offset is. Within one page both are a single snapshot.
    #[serde(default)]
    pub skip: i64,
}

const fn default_published_limit() -> i64 {
    10_000
}

/// Who may appear in a profile sitemap, written once.
///
/// The page and its `total` both select through this. Stating the rule twice is how a count comes
/// to disagree with the rows it counts — and here that disagreement has a shape: the sitemap index
/// advertises a chunk number that the chunk route then answers `404`, so a crawler reports the
/// whole suite as broken. Callers append their own `WHERE` (the `r.handle IS NULL` retirement
/// clause is theirs to state, so the join and the filter stay visible together at the call site).
///
/// A macro rather than a `const` because sqlx 0.9 takes `&'static str` and refuses a `String` as
/// dynamic SQL — correctly, and that guardrail is worth keeping intact. `concat!` glues literals
/// at compile time, so both queries below are still literals and no caller can interpolate into
/// one.
macro_rules! published_eligible {
    () => {
        "WITH candidate AS (
             SELECT handle FROM p_profiles.profile
             UNION
             SELECT seller AS handle FROM p_auction.listing
             EXCEPT
             SELECT handle FROM account WHERE deactivated_at IS NOT NULL
             UNION
             SELECT a.handle FROM workspace w JOIN account a ON a.id = w.page_account_id
              WHERE w.page_name IS NOT NULL AND w.suspended_at IS NULL
                AND a.suspended_at IS NULL
         )
         SELECT c.handle
           FROM candidate c
           LEFT JOIN handle_retirement r ON r.handle = c.handle"
    };
}

/// GET `/v1/profiles/published` — every handle a crawler may index, in bounded pages.
///
/// # What this exists for
///
/// `now.ever.co/{handle}` is the ruled centre of gravity and the thing a seller pays rank to be found
/// through, and **no search engine was ever told it exists** except by crawling a board link. A
/// seller with a profile card and no listing is on no board at all — reachable only through
/// `/v1/search`, which refuses an empty `q` — so that handle had no inbound path whatsoever while
/// the dashboard told its owner to share the address.
///
/// 016 FR-074 wants the sitemap suite to carry canonical public profiles in deterministic chunks.
/// Nothing could enumerate them: `/v1/search` is a lookup and refuses to list the corpus, by
/// design. This is that enumeration, and nothing else reads it.
///
/// # The eligibility rule is the SEARCH reader's, deliberately
///
/// A handle is indexable when it has a profile card or a live listing, and is not retired. That is
/// close to `search::rows`' predicate, and it is repeated here rather than generalised. It is not
/// quite the same set (spec 046): a provider's public page lives at a root handle too, is a page a
/// crawler may index, and is not a seller a search finds. So the candidates here carry a third arm
/// (a workspace's page handle, once its name is published and while it is not suspended) that
/// search does not. And the two are kept apart even where they agree, because they are not the
/// same question. Search asks "may a
/// person find this"; this asks "may a crawler index this". If a future ruling parts them — an
/// opt-out of indexing that still allows search, say — a shared helper would silently apply one
/// answer to both.
///
/// It matches `routes/[handle].tsx`'s four states by construction: unclaimed 404s and is in
/// neither table; held with no card and no listing renders `noindex` and matches neither arm of
/// the union; retired answers 410 and is excluded by the join (D88, and QUESTIONS-QUEUE's "the
/// sitemap must drop retired handles"). The seed corpus lives in its own `seed_*` tables and
/// never joins `p_profiles.profile`, so 016 FR-083's exclusion is free.
///
/// # Two ways to page, because there are two callers
///
/// Ordered by handle throughout. `after` is the keyset cursor and carries the guarantee: a caller
/// holding the previous page's last handle cannot skip or repeat a row while the corpus grows
/// underneath it. `skip` is the chunk address, for the caller that has no previous page to
/// hold — `/sitemap-profiles/7.xml` is a standing URL that must resolve from a cold cache without
/// first reading the six chunks before it. Both are kept because they are not the same question,
/// and the honest statement of the difference is on `PublishedQuery::skip`.
///
/// # `total` is here so the sitemap INDEX can be written
///
/// The protocol forbids nesting one sitemap index inside another, so `/sitemap.xml` has to name
/// every `/sitemap-profiles/{n}.xml` child by itself, which means knowing how many chunks there
/// are before it can emit a byte. Deriving that by walking the cursor to the end would read the
/// whole corpus to learn one number. So the count travels with every page — it is the same
/// eligibility predicate as the page itself, which is the point: a `total` computed by a
/// different rule than the rows would advertise a chunk that answers 404.
///
/// # Errors
/// `503` without a database.
pub async fn published_profiles(
    State(state): State<AppState>,
    Query(query): Query<PublishedQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let limit = query.limit.clamp(1, 10_000);
    let rows = sqlx::query(concat!(
        published_eligible!(),
        "
          WHERE r.handle IS NULL
            AND c.handle > $1
          ORDER BY c.handle ASC
          LIMIT $2 OFFSET $3"
    ))
    .bind(&query.after)
    .bind(limit)
    // Negative would be a database error rather than an empty page; a caller that asks to step
    // back from the start gets the start.
    .bind(query.skip.max(0))
    .fetch_all(&mut *conn)
    .await
    .map_err(service_unavailable)?;
    // Counted through the SAME clause the rows come from, not a second hand-written predicate.
    // `$1`/`$2` are the page's cursor and limit; the count takes neither, so it is the whole
    // corpus rather than the page — which is exactly what the sitemap index needs.
    let total: i64 = sqlx::query_scalar(concat!(
        "SELECT count(*) FROM (",
        published_eligible!(),
        " WHERE r.handle IS NULL) eligible"
    ))
    .fetch_one(&mut *conn)
    .await
    .map_err(service_unavailable)?;

    let handles: Vec<String> = rows
        .iter()
        .map(|row| row.try_get::<String, _>("handle").unwrap_or_default())
        .collect();
    // `next` is the cursor to ask for, or null when this was the last page. Published rather than
    // left for the caller to derive from `handles.len() == limit`, which is wrong exactly once —
    // on a corpus whose size is a multiple of the limit, where it asks for one more page and gets
    // an empty one. Saying so costs a field and removes a class of off-by-one.
    let next = if handles.len() == usize::try_from(limit).unwrap_or(usize::MAX) {
        handles.last().cloned()
    } else {
        None
    };
    Ok(Json(serde_json::json!({
        "handles": handles,
        "next": next,
        "total": total,
        // The chunk size the sitemap suite is cut at, said out loud rather than agreed by
        // coincidence between a Rust constant and a TypeScript one. A reader dividing `total` by
        // its own idea of the chunk size is how the index comes to name a chunk that is not there.
        "chunk": 10_000,
    })))
}

#[cfg(test)]
mod tests {
    use super::{MAX_QUERY, escape_like};

    #[test]
    fn a_visitors_wildcards_are_searched_for_rather_than_obeyed() {
        // The whole point: `%` typed into a search box must look for a percent sign. Left alone it
        // is a LIKE wildcard, and `q=%` becomes an unauthenticated scan of every profile in the
        // market — the unbounded query this route exists to be the bounded alternative to.
        assert_eq!(escape_like("%"), "\\%");
        assert_eq!(escape_like("_"), "\\_");
        assert_eq!(escape_like("50%_off"), "50\\%\\_off");

        // The backslash goes first, or an escape a visitor types smuggles a live wildcard through:
        // `\%` would become `\\%` — an escaped backslash followed by a WILDCARD — if `%` were
        // handled before `\`.
        assert_eq!(escape_like("\\%"), "\\\\\\%");

        // And an ordinary query is untouched, so the escaping cannot be hiding a bug where every
        // search matches nothing.
        assert_eq!(escape_like("maria"), "maria");
        assert_eq!(escape_like("rust-dev"), "rust-dev");
    }

    #[test]
    fn the_cap_is_longer_than_any_name_it_could_match() {
        // A handle caps at 30 characters. A cap below that would refuse a query that could have
        // found something, which is a lookup that says "too long" about a real seller's name.
        // A const block, because clippy is right that this is decided at compile time — which
        // is exactly what makes it worth asserting: the cap and the handle rule are two constants
        // in two crates, and nothing but this line notices if one moves past the other.
        const { assert!(MAX_QUERY > 30) };
    }
}
