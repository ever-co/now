// SPDX-License-Identifier: Apache-2.0
//! Board filters (spec 036 — an amendment to spec 016 FR-037, FR-061 and FR-078).
//!
//! Five optional query parameters on `GET /v1/tags/{slug}/board` and `GET /v1/boards/today` —
//! `run`, `operated_by`, `billing`, `rate`, `starts` — and the same five on MCP's `get_tag_ranking`.
//! A filter narrows a READ and nothing else: it never changes a rank, an order, a price or a refusal
//! (D50 §1), and nothing on the sale path reads it.
//!
//! # Parsed once, before anything is read
//!
//! [`BoardFilter::parse`] canonicalises every value or refuses it with `422` and a sentence naming
//! the parameter and its allowed form (FR-002, spec 016 FR-078), and [`BoardFilter::refuse_on`]
//! refuses a facet that can never match on the requested market (FR-003). Both run before the
//! handler touches the database, so a refused filter costs no query at all.
//!
//! # Evaluated by the owners, over one bound
//!
//! With a filter set, a board is evaluated over the top [`RESORT_POOL`] rows by paid rank — the
//! bound the hours and earned views already disclose — and [`narrow`] asks each facet's OWNER which
//! of the pool's sellers match, in one batched call each (FR-006, FR-016): the profiles plugin for
//! `run` and `operated_by`, the auction plugin for `rate` and `starts`. This module only intersects
//! their answers. Every row keeps the rank it holds on the unfiltered board (FR-005), and the
//! response says how much it searched ([`Population`], FR-010, spec 016 FR-037's disclosure).
//!
//! # No filter, no difference
//!
//! The empty set is not a filter: [`narrow`] returns at once, the board reads exactly as the
//! unfiltered board does, and neither `filters` nor `population` is on the wire (FR-004). The
//! canonical string ([`BoardFilter::canonical`]) is empty for it, which is what keeps the empty set
//! the existing cache key (FR-011).

use std::collections::HashSet;

use axum::http::StatusCode;
use ever_now_plugin_auction::matching::{RateBand, StartsWithin, matching_rate, matching_start};
use ever_now_plugin_profiles::matching::{Run, matching_operator_host, matching_run};
use ever_now_plugin_profiles::operated::{MAX_OPERATOR_HOST, MAX_OPERATOR_TEXT, operator_host};
use serde::ser::SerializeMap as _;
use time::OffsetDateTime;

use crate::board::{Market, RESORT_POOL};

/// The five facets, in the canonical order of the filter string (FR-011).
pub const FACETS: [&str; 5] = ["billing", "operated_by", "rate", "run", "starts"];

/// The longest value a closed vocabulary could hold once trimmed, with room to spare: anything
/// longer is refused before it is lower-cased or compared (spec 016 FR-078).
const MAX_TOKEN: usize = 16;

/// The longest RAW closed-vocabulary value, padding included: a value is trimmed before
/// [`MAX_TOKEN`] applies, so a padded ` 7d ` is a value, and this looser bound keeps the trim
/// itself bounded.
const MAX_RAW_TOKEN: usize = 64;

/// How a team listing bills: per member or as one team rate (spec 037).
///
/// A closed vocabulary today so a wrong value is refused like any other — but spec 037's `billing_mode`
/// does not exist yet, so a well-formed `billing` is refused on every market
/// ([`BoardFilter::refuse_on`], FR-003) and no owner is asked about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Billing {
    /// Each member's time billed at its own rate.
    PerMember,
    /// One rate for the team.
    TeamRate,
}

impl Billing {
    /// Every value.
    pub const ALL: [Self; 2] = [Self::PerMember, Self::TeamRate];

    /// The query spelling.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::PerMember => "per_member",
            Self::TeamRate => "team_rate",
        }
    }

    fn parse(token: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|billing| billing.token() == token)
    }
}

/// A refused filter: `422` and the sentence a caller reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterRefusal(pub String);

impl From<FilterRefusal> for (StatusCode, String) {
    fn from(refusal: FilterRefusal) -> Self {
        (StatusCode::UNPROCESSABLE_ENTITY, refusal.0)
    }
}

impl axum::response::IntoResponse for FilterRefusal {
    fn into_response(self) -> axum::response::Response {
        <(StatusCode, String)>::from(self).into_response()
    }
}

/// The canonical set of facet values on one board request (spec 036 *Key entities*).
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct BoardFilter {
    /// `billing` — parsed, and refused on every market until spec 037.
    pub billing: Option<Billing>,
    /// `operated_by` — the canonical host ([`operator_host`]).
    pub operated_by: Option<String>,
    /// `rate` — an hourly band in US dollars.
    pub rate: Option<RateBand>,
    /// `run` — operated or automated.
    pub run: Option<Run>,
    /// `starts` — within 24 hours or 7 days.
    pub starts: Option<StartsWithin>,
}

/// The sentence for a value outside a closed vocabulary: the parameter and every allowed value.
fn not_one_of(key: &str, allowed: &[&str]) -> FilterRefusal {
    let list = match allowed.split_last() {
        Some((last, first)) if !first.is_empty() => format!("{} or {last}", first.join(", ")),
        Some((last, _)) => (*last).to_owned(),
        None => String::new(),
    };
    FilterRefusal(format!("`{key}` must be {list}"))
}

/// A closed-vocabulary value, canonicalised: trimmed and lower-cased, then matched exactly.
fn closed<T>(
    key: &str,
    value: &str,
    parse: fn(&str) -> Option<T>,
    allowed: &[&str],
) -> Result<T, FilterRefusal> {
    if value.len() > MAX_RAW_TOKEN {
        return Err(not_one_of(key, allowed));
    }
    let value = value.trim();
    if value.len() > MAX_TOKEN {
        return Err(not_one_of(key, allowed));
    }
    parse(&value.to_ascii_lowercase()).ok_or_else(|| not_one_of(key, allowed))
}

impl BoardFilter {
    /// The filter a query names, canonicalised, or the first refusal (FR-001, FR-002).
    ///
    /// `pairs` is every query parameter in request order; parameters that are not facets are the
    /// board's own coordinates or nothing, and are left to the board's own query type. A facet may
    /// appear at most once — a repeat is refused rather than resolved, because "which one wins" is
    /// a rule a caller would have to guess. An empty value is no value: a form left on "any" sends
    /// `run=`, and that is the unfiltered board, not a refusal.
    ///
    /// # Errors
    /// [`FilterRefusal`] naming the parameter and its allowed form.
    pub fn parse<'a>(
        pairs: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Result<Self, FilterRefusal> {
        let mut filter = Self::default();
        let mut seen: HashSet<&str> = HashSet::new();
        for (key, value) in pairs {
            let Some(facet) = FACETS.iter().copied().find(|facet| *facet == key) else {
                continue;
            };
            if !seen.insert(facet) {
                return Err(FilterRefusal(format!(
                    "`{facet}` was given more than once: send each filter at most once"
                )));
            }
            if value.trim().is_empty() {
                continue;
            }
            filter.set(facet, value)?;
        }
        Ok(filter)
    }

    /// Canonicalises one non-empty value into its facet.
    fn set(&mut self, facet: &str, value: &str) -> Result<(), FilterRefusal> {
        match facet {
            "billing" => {
                self.billing = Some(closed(
                    facet,
                    value,
                    Billing::parse,
                    &Billing::ALL.map(Billing::token),
                )?);
            }
            "operated_by" => {
                self.operated_by = Some(operator_host(value).ok_or_else(|| {
                    FilterRefusal(format!(
                        "`operated_by` must be a host such as ever.tech or a link to one: at most \
                         {MAX_OPERATOR_TEXT} characters, naming a host of at most \
                         {MAX_OPERATOR_HOST}"
                    ))
                })?);
            }
            "rate" => {
                self.rate = Some(closed(
                    facet,
                    value,
                    RateBand::parse,
                    &RateBand::ALL.map(RateBand::token),
                )?);
            }
            "run" => self.run = Some(closed(facet, value, Run::parse, &Run::ALL.map(Run::token))?),
            "starts" => {
                self.starts = Some(closed(
                    facet,
                    value,
                    StartsWithin::parse,
                    &StartsWithin::ALL.map(StartsWithin::token),
                )?);
            }
            // `parse` hands over only the names in `FACETS`.
            _ => {}
        }
        Ok(())
    }

    /// Whether no facet is set — the unfiltered board.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.billing.is_none()
            && self.operated_by.is_none()
            && self.rate.is_none()
            && self.run.is_none()
            && self.starts.is_none()
    }

    /// The set facets as `(name, canonical value)`, in [`FACETS`] order.
    fn facets(&self) -> Vec<(&'static str, &str)> {
        let mut out = Vec::with_capacity(FACETS.len());
        if let Some(billing) = self.billing {
            out.push(("billing", billing.token()));
        }
        if let Some(host) = &self.operated_by {
            out.push(("operated_by", host.as_str()));
        }
        if let Some(rate) = self.rate {
            out.push(("rate", rate.token()));
        }
        if let Some(run) = self.run {
            out.push(("run", run.token()));
        }
        if let Some(starts) = self.starts {
            out.push(("starts", starts.token()));
        }
        out
    }

    /// The canonical filter string: `name=value` for each set facet in the fixed order `billing,
    /// operated_by, rate, run, starts`, joined by `&`, absent facets omitted — and `""` for the
    /// empty set (FR-011).
    ///
    /// It is the filter's coordinate in a cache key beside the ones spec 016 FR-061 names, and the
    /// query a canonical board URL carries. Each value is percent-encoded outside RFC 3986's
    /// unreserved set (`A–Z a–z 0–9 - . _ ~`), which leaves every vocabulary token and every
    /// letter-digit-hyphen host exactly as it reads. Injective: the names are fixed and distinct,
    /// and an encoded value holds neither `&` nor `=` — a host may (a domain is whatever the WHATWG
    /// parse admits), and arrives here as `%26` and `%3D` — so two different
    /// filters never share a string.
    #[must_use]
    pub fn canonical(&self) -> String {
        self.facets()
            .into_iter()
            .map(|(name, value)| format!("{name}={}", encoded(value)))
            .collect::<Vec<_>>()
            .join("&")
    }

    /// Refuses a facet that cannot match on `market` (FR-003). `billing` first, because it is
    /// refused everywhere until spec 037's billing mode exists; then the two facets about how an agent or
    /// a team is run, which no person is.
    ///
    /// # Errors
    /// [`FilterRefusal`] with the sentence.
    pub fn refuse_on(&self, market: Market) -> Result<(), FilterRefusal> {
        if self.billing.is_some() {
            return Err(FilterRefusal(
                "billing mode is not available yet: `billing` is not offered on any board until \
                 a team can choose how it bills"
                    .to_owned(),
            ));
        }
        if market == Market::Human {
            for (set, name) in [
                (self.run.is_some(), "run"),
                (self.operated_by.is_some(), "operated_by"),
            ] {
                if set {
                    return Err(FilterRefusal(format!(
                        "this filter does not apply to people: `{name}` is offered on the Agents \
                         and Teams boards"
                    )));
                }
            }
        }
        Ok(())
    }
}

/// `value` percent-encoded outside RFC 3986's unreserved set, upper-case hex.
fn encoded(value: &str) -> String {
    use core::fmt::Write as _;
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Refuses a filter on a board that takes none: `/v1/boards/all` and `/v1/boards/{date}`
/// (OP-036-3). A filter there is refused rather than silently ignored — FR-003's "refused, not
/// silently empty", for a board rather than a facet. An empty value is no
/// filter, as everywhere, and a parameter that is not a facet stays the board's own business,
/// ignored as it always was.
///
/// # Errors
/// [`FilterRefusal`] naming the first facet given a value.
pub fn refuse_any<'a>(
    pairs: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<(), FilterRefusal> {
    for (key, value) in pairs {
        if let Some(facet) = FACETS.iter().find(|facet| **facet == key)
            && !value.trim().is_empty()
        {
            return Err(FilterRefusal(format!(
                "filters are offered on today's board and tag boards only, and `{facet}` was \
                 given here"
            )));
        }
    }
    Ok(())
}

/// The echo every filtered board carries as `filters` (FR-010): the set facets by their query
/// names, canonical values, in the canonical order.
impl serde::Serialize for BoardFilter {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let facets = self.facets();
        let mut map = serializer.serialize_map(Some(facets.len()))?;
        for (name, value) in facets {
            map.serialize_entry(name, value)?;
        }
        map.end()
    }
}

/// The five facets as JSON Schema, in [`FACETS`] order: each one's vocabulary or bound — read from
/// the owners' own enums and constants, the ones [`BoardFilter::parse`] enforces — and the sentence
/// a caller reads about it. MCP's `get_tag_ranking` input schema and the `OpenAPI` parameters are
/// both built from this, so the two surfaces cannot describe two vocabularies (FR-014, FR-015).
#[must_use]
pub fn facet_schemas() -> [(&'static str, serde_json::Value); 5] {
    use serde_json::json;
    [
        (
            "billing",
            json!({
                "type": "string",
                "enum": Billing::ALL.map(Billing::token),
                "description": "Not available yet: refused with 422 on every board until a team \
                     can choose how it bills.",
            }),
        ),
        (
            "operated_by",
            json!({
                "type": "string",
                "maxLength": MAX_OPERATOR_TEXT,
                "description": "Agents and teams only: the host of the published operating_org \
                     link, e.g. ever.tech, or the link itself. Case, a leading www., a trailing \
                     dot, a scheme, a port and a path are ignored; the host may be at most 253 \
                     characters, and the echo in `filters` is the canonical host.",
            }),
        ),
        (
            "rate",
            json!({
                "type": "string",
                "enum": RateBand::ALL.map(RateBand::token),
                "description": "The next slot's floor per hour, in US dollars, in half-open bands \
                     ([25, 50) and so on). A listing in another currency matches none.",
            }),
        ),
        (
            "run",
            json!({
                "type": "string",
                "enum": Run::ALL.map(Run::token),
                "description": "Agents and teams only: operated (the row wears the Operated badge) or \
                     automated (an agent with no operator, or a team with at least one).",
            }),
        ),
        (
            "starts",
            json!({
                "type": "string",
                "enum": StartsWithin::ALL.map(StartsWithin::token),
                "description": "The start the seller's market read would commit to now is within \
                     24 hours or 7 days, and the seller is not paused.",
            }),
        ),
    ]
}

/// What a filtered board searched (FR-010, spec 016 FR-037): the bound, how many rows of the board
/// were inside it, and how many of those matched — before any page was cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Population {
    /// [`RESORT_POOL`]: the top this many rows by paid rank are searched, and no more.
    pub bound: i64,
    /// The rows searched: the board's rows, up to the bound.
    pub searched: i64,
    /// The rows that matched every facet.
    pub matched: i64,
}

/// Narrows a board's rows, in paid-rank order, to the ones `filter` matches, and says what it
/// searched — or does nothing at all and answers `None` for the empty filter (FR-004).
///
/// The rows are cut to the top [`RESORT_POOL`] first (FR-005), then each set facet's owner is asked
/// about the survivors of the facets before it, in one batched call each, and the rows are kept in
/// the order they came: a row's rank travels with it and is never renumbered here.
///
/// # Errors
/// The owners' storage failure; the callers answer `503`, as for every other batch on a board.
pub(crate) async fn narrow<T>(
    conn: &mut sqlx::PgConnection,
    filter: &BoardFilter,
    rows: &mut Vec<T>,
    seller: impl Fn(&T) -> &str,
    now: OffsetDateTime,
) -> Result<Option<Population>, ever_now_core::EverNowError> {
    if filter.is_empty() {
        return Ok(None);
    }
    rows.truncate(usize::try_from(RESORT_POOL).unwrap_or(usize::MAX));
    let searched = rows.len();
    let sellers: Vec<String> = rows.iter().map(|row| seller(row).to_owned()).collect();
    let keep = matching(conn, filter, sellers, now).await?;
    rows.retain(|row| keep.contains(seller(row)));
    Ok(Some(Population {
        bound: RESORT_POOL,
        searched: i64::try_from(searched).unwrap_or(i64::MAX),
        matched: i64::try_from(rows.len()).unwrap_or(i64::MAX),
    }))
}

/// Of `sellers`, the ones every set facet matches: each owner asked once, about the sellers the
/// facets before it left (FR-006).
///
/// `rate` and `starts` describe what the seller's market read would say, and a deactivated seller's
/// market read says it lists nothing (spec 034 US9.2) — so neither facet matches one, whatever its
/// listing row still holds. `billing` never reaches here: [`BoardFilter::refuse_on`] refused it.
async fn matching(
    conn: &mut sqlx::PgConnection,
    filter: &BoardFilter,
    mut sellers: Vec<String>,
    now: OffsetDateTime,
) -> Result<HashSet<String>, ever_now_core::EverNowError> {
    if let Some(run) = filter.run {
        let matched = matching_run(conn, &sellers, run).await?;
        sellers.retain(|seller| matched.contains(seller));
    }
    if let Some(host) = &filter.operated_by {
        let matched = matching_operator_host(conn, &sellers, host).await?;
        sellers.retain(|seller| matched.contains(seller));
    }
    if let Some(band) = filter.rate {
        let matched = matching_rate(conn, &sellers, band).await?;
        sellers.retain(|seller| matched.contains(seller));
    }
    if let Some(within) = filter.starts {
        let matched = matching_start(conn, &sellers, within, now).await?;
        sellers.retain(|seller| matched.contains(seller));
    }
    if filter.rate.is_some() || filter.starts.is_some() {
        let gone = crate::seller_workspace::deactivated_among(conn, &sellers)
            .await
            .map_err(|error| ever_now_core::EverNowError::Upstream {
                service: "postgres".to_owned(),
                message: error.to_string(),
            })?;
        sellers.retain(|seller| !gone.contains(seller));
    }
    Ok(sellers.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(query: &[(&str, &str)]) -> Result<BoardFilter, FilterRefusal> {
        BoardFilter::parse(query.iter().copied())
    }

    fn sentence(query: &[(&str, &str)]) -> String {
        parse(query).expect_err("a refusal").0
    }

    /// A9's vocabulary half: every value outside its vocabulary, every over-long value and every
    /// repeat is refused with a sentence naming the parameter and what it takes. The control: the
    /// valid values parse.
    #[test]
    fn every_bad_value_is_refused_with_its_parameter_named() {
        assert!(
            sentence(&[("rate", "25-49")])
                .contains("`rate` must be lt25, 25-50, 50-100 or 100-plus")
        );
        assert!(sentence(&[("run", "robots")]).contains("`run` must be operated or automated"));
        assert!(sentence(&[("starts", "1d")]).contains("`starts` must be 24h or 7d"));
        assert!(
            sentence(&[("billing", "hourly")])
                .contains("`billing` must be per_member or team_rate")
        );
        let long = format!("{}.tech", "e".repeat(300));
        assert!(sentence(&[("operated_by", &long)]).contains("`operated_by` must be a host"));
        assert!(
            sentence(&[("operated_by", "not a host")])
                .contains("at most 300 characters, naming a host of at most 253")
        );
        assert!(sentence(&[("run", "x".repeat(4_000).as_str())]).contains("`run` must be"));
        // The raw bound is loose and the tight one is on the TRIMMED value.
        // The control: padding past the raw bound, and a long token inside it, are still refused.
        let padded = format!("{0}7d{0}", " ".repeat(30));
        assert_eq!(
            parse(&[("starts", &padded)]).unwrap().starts,
            Some(StartsWithin::Week)
        );
        let overpadded = format!("{0}7d{0}", " ".repeat(40));
        assert!(sentence(&[("starts", &overpadded)]).contains("`starts` must be 24h or 7d"));
        assert!(sentence(&[("starts", " 7d7d7d7d7d7d7d7d7d ")]).contains("`starts` must be"));
        // A link of a card's full 300 characters is a value.
        let link = format!("https://www.ever.tech/{}", "p".repeat(278));
        assert_eq!(
            parse(&[("operated_by", &link)])
                .unwrap()
                .operated_by
                .as_deref(),
            Some("ever.tech")
        );
        let repeated = sentence(&[("run", "operated"), ("starts", "7d"), ("run", "automated")]);
        assert!(
            repeated.contains("`run` was given more than once"),
            "{repeated}"
        );
        // A repeat is a repeat even when one of the two is empty.
        assert!(parse(&[("rate", ""), ("rate", "lt25")]).is_err());

        let all = parse(&[
            ("starts", "7d"),
            ("run", "operated"),
            ("rate", "25-50"),
            ("operated_by", "ever.tech"),
            ("billing", "team_rate"),
            ("market", "team"),
            ("sort", "earned"),
        ])
        .expect("every facet, valid");
        assert_eq!(
            all.canonical(),
            "billing=team_rate&operated_by=ever.tech&rate=25-50&run=operated&starts=7d"
        );
    }

    /// FR-002/A8: order, case, spaces, `www.` and a scheme are spellings, not filters. Empty values
    /// are absent, and the empty set's string is empty — the existing key (FR-011).
    #[test]
    fn spellings_canonicalise_to_one_filter() {
        let a = parse(&[
            ("run", "operated"),
            ("operated_by", "ever.tech"),
            ("starts", "7d"),
        ])
        .unwrap();
        let b = parse(&[
            ("starts", " 7D "),
            ("operated_by", "https://WWW.Ever.Tech/about"),
            ("run", "Operated"),
        ])
        .unwrap();
        assert_eq!(a, b);
        assert_eq!(a.canonical(), b.canonical());
        assert_eq!(
            a.canonical(),
            "operated_by=ever.tech&run=operated&starts=7d"
        );
        assert_eq!(
            serde_json::to_string(&a).unwrap(),
            r#"{"operated_by":"ever.tech","run":"operated","starts":"7d"}"#
        );

        // A host the WHATWG parse admits is a host, and the canonical string encodes what would
        // otherwise read as a separator.
        let odd = parse(&[("operated_by", "a&run=operated.example.")]).unwrap();
        assert_eq!(odd.operated_by.as_deref(), Some("a&run=operated.example"));
        assert_eq!(odd.canonical(), "operated_by=a%26run%3Doperated.example");

        let empty = parse(&[("run", ""), ("rate", "  "), ("limit", "5")]).unwrap();
        assert!(empty.is_empty());
        assert_eq!(empty.canonical(), "");
        assert_eq!(empty, BoardFilter::default());
        // The control: one real value makes it a filter.
        assert!(!parse(&[("rate", "lt25")]).unwrap().is_empty());
    }

    /// FR-003: a facet that can never match on a market is refused, `billing` everywhere.
    #[test]
    fn a_facet_that_cannot_match_is_refused_on_its_market() {
        let run = parse(&[("run", "operated")]).unwrap();
        let host = parse(&[("operated_by", "ever.tech")]).unwrap();
        let billing = parse(&[("billing", "team_rate")]).unwrap();
        let rate = parse(&[("rate", "lt25"), ("starts", "24h")]).unwrap();
        for filter in [&run, &host] {
            let refusal = filter
                .refuse_on(Market::Human)
                .expect_err("people are not run");
            assert!(
                refusal
                    .0
                    .starts_with("this filter does not apply to people"),
                "{refusal:?}"
            );
            assert!(filter.refuse_on(Market::Agent).is_ok());
            assert!(filter.refuse_on(Market::Team).is_ok());
        }
        for market in [Market::Human, Market::Agent, Market::Team] {
            let refusal = billing
                .refuse_on(market)
                .expect_err("billing waits for spec 037");
            assert!(
                refusal.0.starts_with("billing mode is not available yet"),
                "{refusal:?}"
            );
            // The control: rate and start apply to every market.
            assert!(rate.refuse_on(market).is_ok());
        }
    }

    /// Every filter set over the closed vocabularies and a handful of hosts.
    fn every_filter() -> Vec<BoardFilter> {
        let mut out = vec![BoardFilter::default()];
        let hosts = [
            None,
            Some("ever.tech"),
            Some("evertech.example"),
            Some("xn--bcher-kva.example"),
            // Hosts that would forge a facet if a value were not encoded.
            Some("a&run=operated"),
            Some("a"),
            Some("x&rate=lt25"),
        ];
        let billings = core::iter::once(None).chain(Billing::ALL.map(Some));
        for billing in billings {
            for host in hosts {
                for rate in core::iter::once(None).chain(RateBand::ALL.map(Some)) {
                    for run in core::iter::once(None).chain(Run::ALL.map(Some)) {
                        for starts in core::iter::once(None).chain(StartsWithin::ALL.map(Some)) {
                            out.push(BoardFilter {
                                billing,
                                operated_by: host.map(str::to_owned),
                                rate,
                                run,
                                starts,
                            });
                        }
                    }
                }
            }
        }
        out
    }

    /// The first two distinct filters `key` sends to one string, or `None` when it is injective.
    fn collision(key: impl Fn(&BoardFilter) -> String) -> Option<(BoardFilter, BoardFilter)> {
        let mut seen: std::collections::HashMap<String, BoardFilter> =
            std::collections::HashMap::new();
        for filter in every_filter() {
            if let Some(earlier) = seen.insert(key(&filter), filter.clone())
                && earlier != filter
            {
                return Some((earlier, filter));
            }
        }
        None
    }

    /// **A8 / SC-002, the key half.** Equal filter sets share a string and different ones never do.
    /// The control: a key builder that drops one facet — any one of the five — collides, so the
    /// check would catch the drop.
    #[test]
    fn the_canonical_string_is_injective_and_a_dropped_facet_is_caught() {
        assert_eq!(collision(BoardFilter::canonical), None);
        for dropped in FACETS {
            let without = |filter: &BoardFilter| {
                filter
                    .facets()
                    .into_iter()
                    .filter(|(name, _)| *name != dropped)
                    .map(|(name, value)| format!("{name}={value}"))
                    .collect::<Vec<_>>()
                    .join("&")
            };
            assert!(
                collision(without).is_some(),
                "dropping `{dropped}` went unnoticed"
            );
        }
        // And a builder that wrote values unencoded collides on a host carrying `&` and `=`.
        let unencoded = |filter: &BoardFilter| {
            filter
                .facets()
                .into_iter()
                .map(|(name, value)| format!("{name}={value}"))
                .collect::<Vec<_>>()
                .join("&")
        };
        assert!(
            collision(unencoded).is_some(),
            "an unencoded value went unnoticed"
        );
    }
}
