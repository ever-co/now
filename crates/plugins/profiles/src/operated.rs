// SPDX-License-Identifier: Apache-2.0
//! How an agent or a team says it is run (spec 031, D117).
//!
//! Nine facts on the card. Two are private: `ever_ops_link`, which names the Ever Ops agent, team
//! or person that operates this profile, and `badges_hidden`, the badges its owner switched off.
//! The rest are statements the provider makes in public, directly or through the badges they
//! produce: `managed_by` (the Operated badge, the "Ops" label), `automated` (no human operator at
//! all), the model behind the agent, how closely it is supervised, its skills, a summary of its
//! experience, and its track record.
//!
//! # No validator here reads `kind`
//!
//! D50 §1. Every field is accepted on every card. Which ones the dashboard OFFERS follows the kind,
//! and so does which badges they produce ([`crate::badges`]), but nothing here refuses a field
//! because of what the seller is. A person linked to Ever Ops is a real case — a human engagement
//! run through it — and stores the link like anybody else; the Operated badge simply never renders
//! on a person.
//!
//! # Private stays private by construction
//!
//! [`read`] is the only function that returns the link or the switch-offs, and it has two callers:
//! the owner's own reads and the save that resolves a body against what is stored. The public reads
//! in [`crate::store`] select what the badge derivation needs as booleans
//! ([`crate::badges::BadgeFacts`]), never the values — so a surface built next year on
//! [`crate::store::profile`] cannot render the link, because it never had it.
//!
//! # Four of the fields are screened
//!
//! The model line, the skills, the experience summary and the track record are seller-authored
//! public text (D85), each on its own moderation surface. A HELD value is never written: the save
//! stores the live value instead, so the row only ever holds published bytes and the public reads
//! need no filter. The skills list and the track record are each screened as ONE text — their
//! canonical JSON ([`skills_text`], [`track_record_text`]) — because an approval must be able to
//! write back exactly what was approved, and JSON is the spelling that round-trips.

use std::collections::HashSet;

use ever_now_core::{EverNowError, Result};
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, Row};
use time::OffsetDateTime;

use crate::store::{clean_text, upstream};

/// The one value `managed_by` may hold: the profile is operated through Ever Ops (D117).
pub const EVER_OPS: &str = "ever-ops";

/// What the Ever Ops side of a link may be.
pub const LINK_KINDS: &[&str] = &["agent", "team", "human"];

/// How closely an agent is supervised. A different fact from `automated`: an operated agent may run
/// autonomously between check-ins, and the card says both.
pub const AUTONOMY: &[&str] = &["supervised", "autonomous"];

/// The badges an owner may switch off. The kind badge is not among them: it is the per-row
/// bot disclosure (D54 consequence 3), and a seller who could hide it could hide what they are.
pub const HIDEABLE_BADGES: &[&str] = &["ops", "automated"];

/// The kind badges, named so the refusal for hiding one can say which it was.
const KIND_BADGES: &[&str] = &["human", "agent", "team"];

/// The longest Ever Ops origin a link may name.
pub const MAX_INSTANCE_URL: usize = 200;

/// The longest Ever Ops id a link may carry — Ever Ops's `UUIDv7` ids by value, with room to spare.
pub const MAX_REF: usize = 64;

/// The model line: "Claude Opus 5.5 via Ever Ops", not a paragraph.
pub const MAX_MODEL_INFO: usize = 120;

/// The experience summary: half a bio.
pub const MAX_EXPERIENCE: usize = 500;

/// How many skills a card lists, and how long one may be.
pub const MAX_SKILLS: usize = 20;
/// See [`MAX_SKILLS`].
pub const MAX_SKILL: usize = 40;

/// How many past engagements a track record lists.
pub const MAX_TRACK_RECORD: usize = 20;

const MAX_PROJECT: usize = 80;
const MAX_ROLE: usize = 60;
const MAX_OPERATOR: usize = 60;
const MAX_OUTCOME: usize = 200;

/// 🔒 Which Ever Ops instance operates this profile, and the agent, team or person there that does.
///
/// The owner's statement, like every other card field (any instance may set it, hosted or
/// self-hosted, with no pre-review). Private because it names a deployment and its internal ids,
/// which are nobody's business but the owner's and that instance's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EverOpsLink {
    /// The instance's origin: `https://ops-app.ever.co`, or a self-hosted one. `https` only.
    pub instance_url: String,
    /// One of [`LINK_KINDS`].
    pub kind: String,
    /// The operating agent, team or person's id on that instance. Opaque, ≤ [`MAX_REF`].
    #[serde(rename = "ref")]
    pub reference: String,
    /// The provider's id on that instance. Opaque, ≤ [`MAX_REF`].
    pub provider_ref: String,
}

/// One past engagement on an agent's track record.
///
/// `project` and `from` are what make an entry an entry. The rest may be absent: an automated
/// agent's engagement has no operator, and an outcome is a statement a provider may not be able to
/// make yet about work still running. `operator` names a person in public, which is the provider's
/// statement and the provider's responsibility (OP-031-4), and it is screened like the rest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrackEntry {
    /// What the engagement was, ≤80 chars.
    pub project: String,
    /// What the agent did on it, ≤60 chars.
    #[serde(default)]
    pub role: Option<String>,
    /// The person who operated it, ≤60 chars.
    #[serde(default)]
    pub operator: Option<String>,
    /// What came of it, ≤200 chars.
    #[serde(default)]
    pub outcome: Option<String>,
    /// The month it started, `YYYY-MM`.
    pub from: String,
    /// The month it ended, `YYYY-MM`; `None` while it runs.
    #[serde(default)]
    pub to: Option<String>,
}

/// The nine facts as they are stored. Empty lists mean "none" and are stored as `NULL`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Operated {
    /// [`EVER_OPS`] or `None`.
    pub managed_by: Option<String>,
    /// 🔒 The link, or `None`.
    pub ever_ops_link: Option<EverOpsLink>,
    /// `true` no human operator, `false` operated, `None` not stated.
    pub automated: Option<bool>,
    /// The model line.
    pub model_info: Option<String>,
    /// One of [`AUTONOMY`].
    pub autonomy: Option<String>,
    /// In the provider's order.
    pub skills: Vec<String>,
    /// The experience summary.
    pub experience_summary: Option<String>,
    /// In the provider's order.
    pub track_record: Vec<TrackEntry>,
    /// 🔒 A subset of [`HIDEABLE_BADGES`].
    pub badges_hidden: Vec<String>,
}

/// What one save submitted, field by field. `None` leaves the stored value alone.
///
/// Three fields have no empty spelling — a mark, a link, a yes/no — so they take `Some(None)`
/// (a JSON `null`) to clear. The text fields clear with an empty string and the lists with an empty
/// list, which is the hold rule the rest of the card already follows.
#[derive(Debug, Clone, Default)]
pub struct Submitted {
    /// `Some(None)` or `Some(Some(""))` clears.
    pub managed_by: Option<Option<String>>,
    /// `Some(None)` clears the link, and the mark with it.
    pub ever_ops_link: Option<Option<EverOpsLink>>,
    /// `Some(None)` clears.
    pub automated: Option<Option<bool>>,
    /// `Some("")` clears.
    pub model_info: Option<String>,
    /// `Some("")` clears.
    pub autonomy: Option<String>,
    /// `Some(vec![])` clears.
    pub skills: Option<Vec<String>>,
    /// `Some("")` clears.
    pub experience_summary: Option<String>,
    /// `Some(vec![])` clears.
    pub track_record: Option<Vec<TrackEntry>>,
    /// `Some(vec![])` shows every badge again.
    pub badges_hidden: Option<Vec<String>>,
}

fn trimmed(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn some_trimmed(value: Option<&str>) -> Option<String> {
    value.and_then(trimmed)
}

/// The submitted value over the stored one: absent keeps, empty clears.
fn held(submitted: Option<String>, stored: Option<&String>) -> Option<String> {
    match submitted {
        None => stored.cloned(),
        Some(value) => trimmed(&value),
    }
}

/// Whether a parsed address is an origin and nothing more: a host, no credentials, no path beyond
/// the root, no query, no fragment.
fn is_bare_origin(parsed: &url::Url) -> bool {
    parsed.has_host()
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && matches!(parsed.path(), "" | "/")
        && parsed.query().is_none()
        && parsed.fragment().is_none()
}

/// A submitted link with its whitespace removed and its instance spelled as an origin, so two
/// spellings of one instance (`https://ops-app.ever.co/`, `HTTPS://OPS-APP.EVER.CO`) store as one.
///
/// Only an address that already IS an origin is respelled. One with a path or credentials is kept as
/// typed, so [`validate_link`] refuses it in words rather than this quietly cutting it down to
/// something the owner did not write.
fn normalize_link(link: &EverOpsLink) -> EverOpsLink {
    let instance_url = link.instance_url.trim().to_owned();
    let instance_url = url::Url::parse(&instance_url)
        .ok()
        .filter(is_bare_origin)
        .map_or(instance_url, |parsed| parsed.origin().ascii_serialization());
    EverOpsLink {
        instance_url,
        kind: link.kind.trim().to_owned(),
        reference: link.reference.trim().to_owned(),
        provider_ref: link.provider_ref.trim().to_owned(),
    }
}

fn normalize_entry(entry: &TrackEntry) -> TrackEntry {
    TrackEntry {
        project: entry.project.trim().to_owned(),
        role: some_trimmed(entry.role.as_deref()),
        operator: some_trimmed(entry.operator.as_deref()),
        outcome: some_trimmed(entry.outcome.as_deref()),
        from: entry.from.trim().to_owned(),
        to: some_trimmed(entry.to.as_deref()),
    }
}

/// What a save stores: each submitted field over the stored one, then [`validate`]d.
///
/// **Removing the link removes the mark in the same write** (FR-008): the mark is a statement about
/// the link, and a mark with nothing behind it is the one state the `CHECK` refuses. The exception is
/// a body that removes the link AND asks for the mark, which is a contradiction the person typing is
/// owed a sentence about, so it reaches [`validate`] and is refused there.
///
/// # Errors
/// [`EverNowError::Invalid`] naming the first rule the result breaks, in words for the person typing.
pub fn resolve(stored: &Operated, submitted: Submitted) -> Result<Operated> {
    let asked_for_the_mark = submitted
        .managed_by
        .as_ref()
        .is_some_and(|mark| some_trimmed(mark.as_deref()).is_some());
    let ever_ops_link = match submitted.ever_ops_link {
        None => stored.ever_ops_link.clone(),
        Some(link) => link.as_ref().map(normalize_link),
    };
    let managed_by = match submitted.managed_by {
        None => stored.managed_by.clone(),
        Some(mark) => some_trimmed(mark.as_deref()),
    };
    let managed_by = if ever_ops_link.is_none() && !asked_for_the_mark {
        None
    } else {
        managed_by
    };
    let mut badges_hidden: Vec<String> = Vec::new();
    for badge in submitted
        .badges_hidden
        .unwrap_or_else(|| stored.badges_hidden.clone())
    {
        let badge = badge.trim().to_owned();
        if !badges_hidden.contains(&badge) {
            badges_hidden.push(badge);
        }
    }
    let resolved = Operated {
        managed_by,
        ever_ops_link,
        automated: submitted.automated.unwrap_or(stored.automated),
        model_info: held(submitted.model_info, stored.model_info.as_ref()),
        autonomy: held(submitted.autonomy, stored.autonomy.as_ref()),
        skills: submitted.skills.map_or_else(
            || stored.skills.clone(),
            |skills| skills.iter().filter_map(|skill| trimmed(skill)).collect(),
        ),
        experience_summary: held(
            submitted.experience_summary,
            stored.experience_summary.as_ref(),
        ),
        track_record: submitted.track_record.map_or_else(
            || stored.track_record.clone(),
            |entries| entries.iter().map(normalize_entry).collect(),
        ),
        badges_hidden,
    };
    validate(&resolved)?;
    Ok(resolved)
}

/// Validates the nine facts. Refusal text is written for the person typing; none of it names a
/// ruling, because a seller cannot look one up.
///
/// # Errors
/// [`EverNowError::Invalid`] naming the first rule broken.
pub fn validate(facts: &Operated) -> Result<()> {
    if let Some(mark) = facts.managed_by.as_deref() {
        if mark != EVER_OPS {
            return Err(EverNowError::invalid(format!(
                "managed_by is `{EVER_OPS}` or nothing. It says this profile is operated through \
                 Ever Ops"
            )));
        }
        if facts.ever_ops_link.is_none() {
            // D117: the mark shows only on a profile linked to Ever Ops. Refused in the sentence
            // the dashboard shows beside the disabled toggle.
            return Err(EverNowError::invalid(
                "the Operated badge needs the Ever Ops link that operates this profile. Add the \
                 link first, then switch the badge on",
            ));
        }
    }
    if let Some(link) = facts.ever_ops_link.as_ref() {
        validate_link(link)?;
    }
    if let Some(autonomy) = facts.autonomy.as_deref()
        && !AUTONOMY.contains(&autonomy)
    {
        return Err(EverNowError::invalid(
            "autonomy is `supervised` or `autonomous`: whether a person checks the agent's work \
             as it goes, or it works on its own",
        ));
    }
    if let Some(line) = facts.model_info.as_deref() {
        clean_text(line, "the model line", MAX_MODEL_INFO)?;
    }
    if let Some(summary) = facts.experience_summary.as_deref() {
        clean_text(summary, "the experience summary", MAX_EXPERIENCE)?;
    }
    validate_skills(&facts.skills)?;
    validate_track_record(&facts.track_record)?;
    validate_badges_hidden(&facts.badges_hidden)
}

/// The opaque id rule shared by `ref` and `provider_ref`.
fn validate_ref(value: &str, what: &str) -> Result<()> {
    let ok = !value.is_empty()
        && value.chars().count() <= MAX_REF
        && !value.chars().any(|c| c.is_control() || c.is_whitespace());
    if ok {
        Ok(())
    } else {
        Err(EverNowError::invalid(format!(
            "the Ever Ops link's {what} is the id Ever Ops gave you: 1 to {MAX_REF} characters, no spaces"
        )))
    }
}

/// FR-002: `{instance_url, kind, ref, provider_ref}`, each well formed.
///
/// **`https` only, loopback included.** FR-002 allows plain `http` on loopback for tests, and this
/// crate has no honest way to know it is running one: a flag the binary reads would be a production
/// posture that can drift into accepting `http`. So the store refuses `http` everywhere and the
/// tests' own Ever Ops is `https://127.0.0.1:…` — a link is a stored statement, never fetched here,
/// so a test needs no certificate to store one.
///
/// 🛑 **This is not an SSRF guard.** It checks the shape of a stored statement. Anything that later
/// CALLS the instance named here (an activation check, a webhook) needs its own outbound guard:
/// a well-formed `https` origin may still resolve to a private address.
///
/// # Errors
/// [`EverNowError::Invalid`] naming the part that is wrong.
pub fn validate_link(link: &EverOpsLink) -> Result<()> {
    let origin = || {
        EverNowError::invalid(format!(
            "the Ever Ops link's instance_url is the address of the Ever Ops you run on, like \
             https://ops-app.ever.co: https, at most {MAX_INSTANCE_URL} characters, with no path"
        ))
    };
    if link.instance_url.chars().count() > MAX_INSTANCE_URL {
        return Err(origin());
    }
    let parsed = url::Url::parse(&link.instance_url).map_err(|_| origin())?;
    if parsed.scheme() != "https" || !is_bare_origin(&parsed) {
        return Err(origin());
    }
    if !LINK_KINDS.contains(&link.kind.as_str()) {
        return Err(EverNowError::invalid(
            "the Ever Ops link's kind is `agent`, `team` or `human`: what operates this profile there",
        ));
    }
    validate_ref(&link.reference, "ref")?;
    validate_ref(&link.provider_ref, "provider_ref")
}

/// At most [`MAX_SKILLS`], each a short phrase, none twice.
///
/// # Errors
/// [`EverNowError::Invalid`] naming the first skill that breaks a rule.
pub fn validate_skills(skills: &[String]) -> Result<()> {
    if skills.len() > MAX_SKILLS {
        return Err(EverNowError::invalid(format!(
            "list at most {MAX_SKILLS} skills. Keep the ones a buyer would search for"
        )));
    }
    let mut seen = HashSet::new();
    for skill in skills {
        if skill.trim().is_empty() {
            return Err(EverNowError::invalid("a skill needs at least one word"));
        }
        clean_text(skill, "a skill", MAX_SKILL)?;
        if !seen.insert(skill.to_lowercase()) {
            return Err(EverNowError::invalid(format!(
                "`{skill}` is listed twice. Each skill is one entry"
            )));
        }
    }
    Ok(())
}

/// `YYYY-MM` with a real month.
fn is_month(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 7 || bytes[4] != b'-' {
        return false;
    }
    let digits = |range: core::ops::Range<usize>| bytes[range].iter().all(u8::is_ascii_digit);
    if !digits(0..4) || !digits(5..7) {
        return false;
    }
    matches!(value[5..7].parse::<u8>(), Ok(1..=12))
}

/// At most [`MAX_TRACK_RECORD`] engagements, each with a project and a start month, ending no
/// earlier than it started.
///
/// # Errors
/// [`EverNowError::Invalid`] naming the engagement, counted from 1, and what is wrong with it.
pub fn validate_track_record(entries: &[TrackEntry]) -> Result<()> {
    if entries.len() > MAX_TRACK_RECORD {
        return Err(EverNowError::invalid(format!(
            "a track record lists at most {MAX_TRACK_RECORD} engagements. Keep the ones that say \
             most about the work"
        )));
    }
    for (index, entry) in entries.iter().enumerate() {
        let n = index + 1;
        if entry.project.trim().is_empty() {
            return Err(EverNowError::invalid(format!(
                "engagement {n} needs a project: what the work was"
            )));
        }
        clean_text(
            &entry.project,
            &format!("engagement {n}'s project"),
            MAX_PROJECT,
        )?;
        for (value, what, max) in [
            (entry.role.as_deref(), "role", MAX_ROLE),
            (entry.operator.as_deref(), "operator", MAX_OPERATOR),
            (entry.outcome.as_deref(), "outcome", MAX_OUTCOME),
        ] {
            if let Some(value) = value {
                clean_text(value, &format!("engagement {n}'s {what}"), max)?;
            }
        }
        for month in core::iter::once(&entry.from).chain(entry.to.as_ref()) {
            if !is_month(month) {
                return Err(EverNowError::invalid(format!(
                    "engagement {n}: `{month}` is not a month. Write it as YYYY-MM, like 2026-03"
                )));
            }
        }
        // `YYYY-MM` sorts as text exactly as it sorts as time, which is why the format is fixed.
        if let Some(to) = entry.to.as_deref()
            && to < entry.from.as_str()
        {
            return Err(EverNowError::invalid(format!(
                "engagement {n} ends in {to}, before it starts in {}. Check the two months",
                entry.from
            )));
        }
    }
    Ok(())
}

/// Only [`HIDEABLE_BADGES`] may be switched off.
///
/// # Errors
/// [`EverNowError::Invalid`], with the reason a kind badge cannot be hidden when that was the attempt.
pub fn validate_badges_hidden(hidden: &[String]) -> Result<()> {
    for badge in hidden {
        if HIDEABLE_BADGES.contains(&badge.as_str()) {
            continue;
        }
        if KIND_BADGES.contains(&badge.as_str()) {
            return Err(EverNowError::invalid(format!(
                "the {badge} badge tells every buyer what kind of seller you are, so it cannot be \
                 switched off. Only the Operated and Automated badges can be"
            )));
        }
        return Err(EverNowError::invalid(format!(
            "`{badge}` is not a badge you can switch off. Only `ops` and `automated` can be"
        )));
    }
    Ok(())
}

/// The link kind that names who answers for an agent or a team (FR-011).
pub const OPERATING_ORG: &str = "operating_org";

/// Whether a card of `kind` can be operated by anybody: an agent or a team. A person is not
/// (FR-011), so a person's `operating_org` link names nobody — on the card, and to the board
/// filter that reads the same rule ([`crate::matching::matching_operator_host`]).
#[must_use]
pub fn names_an_operator(kind: &str) -> bool {
    matches!(kind, "agent" | "team")
}

/// The longest host "operated by" names (spec 036 FR-002): DNS's own limit, on the HOST.
pub const MAX_OPERATOR_HOST: usize = 253;

/// The most text the "operated by" filter reads, in bytes: a link's own limit
/// ([`crate::store::MAX_LINK_URL`]), so any link a card holds can be pasted into the filter whole
/// and still name its host (spec 036 FR-002).
pub const MAX_OPERATOR_TEXT: usize = crate::store::MAX_LINK_URL;

/// Whether `text` opens with a URL scheme — RFC 3986's `ALPHA *( ALPHA / DIGIT / "+" / "-" / "." )`
/// then `://` — at its START. A scheme-looking run later in the text is not one: `ever.tech/?r=
/// https://x` is a host with a query, not a URL whose scheme is `ever.tech/?r=https`.
fn opens_with_scheme(text: &str) -> bool {
    text.split_once("://").is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    })
}

/// A link's host as "operated by" reads it, with its port: THE one parse behind both the card's
/// line ([`operated_by`]) and the board filter's key ([`operator_host`]), so the line a buyer reads
/// and the filter they type cannot read one URL two ways.
///
/// The text is trimmed and bounded at [`MAX_OPERATOR_TEXT`] bytes before anything else, so an
/// oversized value costs a comparison and never a parse (spec 016 FR-078). Without a scheme at its
/// start it is read as `http://{text}`; only `http(s)` is a link. The host is the `url` crate's
/// WHATWG parse — which lower-cases ASCII and IDNA-maps the rest to ASCII by UTS 46, so nothing here
/// lower-cases ahead of it (a Rust `to_lowercase` maps a final `Σ` to `ς` and `ẞ` to `ß`, which UTS 46
/// does not) — with EVERY trailing dot dropped from a domain (`ever.tech.` and `ever.tech..` are
/// `ever.tech`) and a domain with an empty label left in it (`a..b`, `.a`) naming nobody, so the
/// host named reads back as itself (spec 036); an IPv4 address as written
/// and an IPv6 one in brackets. `None` past [`MAX_OPERATOR_HOST`]. The card's "operated by" line
/// reads its host through this same function, so the line and the filter keep agreeing.
fn link_host(text: &str) -> Option<(String, Option<u16>)> {
    let text = text.trim();
    if text.is_empty() || text.len() > MAX_OPERATOR_TEXT {
        return None;
    }
    let absolute = if opens_with_scheme(text) {
        std::borrow::Cow::Borrowed(text)
    } else {
        std::borrow::Cow::Owned(format!("http://{text}"))
    };
    let parsed = url::Url::parse(&absolute).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let host = match parsed.host()? {
        url::Host::Domain(domain) => {
            let domain = domain.trim_end_matches('.');
            if domain.split('.').any(str::is_empty) {
                return None;
            }
            domain.to_owned()
        }
        url::Host::Ipv4(address) => address.to_string(),
        url::Host::Ipv6(address) => format!("[{address}]"),
    };
    (host.len() <= MAX_OPERATOR_HOST).then(|| (host, parsed.port()))
}

/// The host "operated by" is keyed on (spec 036 FR-002), from a link's URL or from what a buyer
/// typed into the filter — the same function for both, so the two sides cannot normalise apart.
///
/// [`link_host`]'s host with its port dropped and EVERY leading `www.` label dropped — never the
/// whole host, which has no empty label to be left with. Every link whose card line names a host
/// has one here: the line is built from the same parse.
///
/// Idempotent: the host it names names itself (no trailing dot, no empty label, no leading `www.`),
/// so the canonical form a filter is echoed and redirected under is never re-canonicalised into a
/// different one (spec 036). `apps/web/board-filter.mjs` transcribes it,
/// and `tests/operator_hosts.json` holds the two to the same vectors.
#[must_use]
pub fn operator_host(text: &str) -> Option<String> {
    link_host(text).map(|(host, _)| {
        let mut name = host.as_str();
        while let Some(rest) = name.strip_prefix("www.") {
            name = rest;
        }
        name.to_owned()
    })
}

/// "operated by {name}": who answers for an agent or a team (FR-011).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperatedBy {
    /// The link's label, or its host when it has none — what the web's link text already shows.
    pub name: String,
    /// The link's click identity. The line links to `/out/{id}`, counted like every other link.
    pub link_id: String,
}

/// The provider behind an agent or a team: its first PUBLISHED `operating_org` link, in card order.
///
/// Published only, whoever is reading — a held destination is off the card for its owner's
/// projection too, because "operated by" is a public statement and the owner's read shows what the
/// public sees. `None` on a person (FR-011: a person is not operated by anybody) and when no such
/// link is published.
#[must_use]
pub fn operated_by(kind: &str, links: &[crate::store::LinkRow]) -> Option<OperatedBy> {
    if !names_an_operator(kind) {
        return None;
    }
    let link = links
        .iter()
        .find(|link| link.kind == OPERATING_ORG && link.is_published())?;
    // The host by the filter's own parse, so the line and `operated_by=` read one URL one way.
    let name = link.label.clone().or_else(|| {
        link_host(&link.url).map(|(host, port)| match port {
            Some(port) => format!("{host}:{port}"),
            None => host,
        })
    })?;
    Some(OperatedBy {
        name,
        link_id: link.id.clone(),
    })
}

fn to_json<T: Serialize>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|error| EverNowError::internal(error.to_string()))
}

/// The bytes the skills list is screened as, and what an approval writes back: its canonical JSON.
/// `None` for no skills — nothing is not content, and clearing a list is not screened.
#[must_use]
pub fn skills_text(skills: &[String]) -> Option<String> {
    if skills.is_empty() {
        return None;
    }
    serde_json::to_string(skills).ok()
}

/// The bytes the track record is screened as: its canonical JSON, every key present on every entry,
/// in [`TrackEntry`]'s field order. `None` for an empty record.
#[must_use]
pub fn track_record_text(entries: &[TrackEntry]) -> Option<String> {
    if entries.is_empty() {
        return None;
    }
    serde_json::to_string(entries).ok()
}

/// A stored track-record entry, read LENIENTLY: unknown keys are ignored.
///
/// [`TrackEntry`] refuses unknown keys, and that is right for a request body — a caller who sent a
/// field this build does not store is owed a refusal. It is wrong for a stored row. A row written
/// by a newer build during a rolling deploy, or repaired by hand, would otherwise make every read
/// of that seller fail — the public card, and through it nothing worse; but this type is what keeps
/// "a key this build does not know" from ever being an outage.
#[derive(Deserialize)]
struct StoredEntry {
    project: String,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    operator: Option<String>,
    #[serde(default)]
    outcome: Option<String>,
    from: String,
    #[serde(default)]
    to: Option<String>,
}

impl From<StoredEntry> for TrackEntry {
    fn from(stored: StoredEntry) -> Self {
        Self {
            project: stored.project,
            role: stored.role,
            operator: stored.operator,
            outcome: stored.outcome,
            from: stored.from,
            to: stored.to,
        }
    }
}

/// A stored Ever Ops link, read as leniently as [`StoredEntry`] and for the same reason.
#[derive(Deserialize)]
struct StoredLink {
    instance_url: String,
    kind: String,
    #[serde(rename = "ref")]
    reference: String,
    provider_ref: String,
}

/// A stored track record. `None` and an empty array are both "no record".
///
/// A record that does not parse even leniently — a hand-repaired row missing its `project` — reads
/// as NO record with a warning, never as an error: what a reader is shown about one engagement is
/// not worth a failed page, and the row itself is left alone (a save that does not carry a track
/// record does not write the column — see [`apply`]).
pub(crate) fn parse_track_record(handle: &str, stored: Option<&str>) -> Vec<TrackEntry> {
    let Some(text) = stored else {
        return Vec::new();
    };
    match serde_json::from_str::<Vec<StoredEntry>>(text) {
        Ok(entries) => entries.into_iter().map(TrackEntry::from).collect(),
        Err(error) => {
            tracing::warn!(
                handle,
                %error,
                "a stored track record does not parse; it is shown as no record"
            );
            Vec::new()
        }
    }
}

/// A stored Ever Ops link, by the rule [`parse_track_record`] follows: unknown keys ignored, and
/// one that does not parse at all reads as no link with a warning.
fn parse_link(handle: &str, stored: Option<&str>) -> Option<EverOpsLink> {
    let text = stored?;
    match serde_json::from_str::<StoredLink>(text) {
        Ok(link) => Some(EverOpsLink {
            instance_url: link.instance_url,
            kind: link.kind,
            reference: link.reference,
            provider_ref: link.provider_ref,
        }),
        Err(error) => {
            tracing::warn!(
                handle,
                %error,
                "a stored Ever Ops link does not parse; it is shown as no link"
            );
            None
        }
    }
}

/// The published facts the public card and the owner's dashboard show — and only those two.
///
/// A read of its own rather than columns on [`crate::store::ProfileRow`], because that row feeds
/// every board, the rank claim, the earned pool, the avatar and the OG card, and none of them
/// renders a track record: twenty engagements a row, read and thrown away, on the busiest pages in
/// the product. Those reads carry only the badge facts, as booleans.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Published {
    /// The model line.
    pub model_info: Option<String>,
    /// One of [`AUTONOMY`].
    pub autonomy: Option<String>,
    /// In the provider's order.
    pub skills: Vec<String>,
    /// The experience summary.
    pub experience_summary: Option<String>,
    /// In the provider's order.
    pub track_record: Vec<TrackEntry>,
}

/// The published facts of one card, or the empty set when there is no card.
///
/// Only published bytes are ever stored in these columns (a held value is never written), so this
/// public read needs no gate of its own.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure. Never on a stored value: see [`parse_track_record`].
pub async fn published(conn: &mut PgConnection, handle: &str) -> Result<Published> {
    let Some(row) = sqlx::query(
        "SELECT model_info, autonomy, skills, experience_summary,
                track_record::TEXT AS track_record
         FROM p_profiles.profile WHERE handle = $1",
    )
    .bind(handle)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?
    else {
        return Ok(Published::default());
    };
    let skills: Option<Vec<String>> = row.try_get("skills").map_err(upstream)?;
    let track: Option<String> = row.try_get("track_record").map_err(upstream)?;
    Ok(Published {
        model_info: row.try_get("model_info").map_err(upstream)?,
        autonomy: row.try_get("autonomy").map_err(upstream)?,
        skills: skills.unwrap_or_default(),
        experience_summary: row.try_get("experience_summary").map_err(upstream)?,
        track_record: parse_track_record(handle, track.as_deref()),
    })
}

/// 🔒 **The private read**: every fact, the link and the switch-offs included, or `None` when the
/// handle has no card. Callers: the owner's reads, and the save resolving a body against it.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure. A stored value that does not parse reads as absent
/// (see [`parse_track_record`]), and [`apply`] leaves its column alone unless the save replaces it.
pub async fn read(conn: &mut PgConnection, handle: &str) -> Result<Option<Operated>> {
    let Some(row) = sqlx::query(
        "SELECT managed_by, ever_ops_link::TEXT AS ever_ops_link, automated, model_info, autonomy,
                skills, experience_summary, track_record::TEXT AS track_record, badges_hidden
         FROM p_profiles.profile WHERE handle = $1",
    )
    .bind(handle)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?
    else {
        return Ok(None);
    };
    let link: Option<String> = row.try_get("ever_ops_link").map_err(upstream)?;
    let track: Option<String> = row.try_get("track_record").map_err(upstream)?;
    let skills: Option<Vec<String>> = row.try_get("skills").map_err(upstream)?;
    Ok(Some(Operated {
        managed_by: row.try_get("managed_by").map_err(upstream)?,
        ever_ops_link: parse_link(handle, link.as_deref()),
        automated: row.try_get("automated").map_err(upstream)?,
        model_info: row.try_get("model_info").map_err(upstream)?,
        autonomy: row.try_get("autonomy").map_err(upstream)?,
        skills: skills.unwrap_or_default(),
        experience_summary: row.try_get("experience_summary").map_err(upstream)?,
        track_record: parse_track_record(handle, track.as_deref()),
        badges_hidden: row.try_get("badges_hidden").map_err(upstream)?,
    }))
}

/// Every column [`write`] can set, by name — what [`apply`] narrows to the ones a save touched.
const COLUMNS: [&str; 9] = [
    "managed_by",
    "ever_ops_link",
    "automated",
    "model_info",
    "autonomy",
    "skills",
    "experience_summary",
    "track_record",
    "badges_hidden",
];

/// The columns a submission touches: the fields it carried, plus the mark when it removed the link
/// (FR-008 — the mark goes with the link, in the same write).
fn touched(submitted: &Submitted) -> Vec<&'static str> {
    let carried = [
        submitted.managed_by.is_some() || matches!(submitted.ever_ops_link, Some(None)),
        submitted.ever_ops_link.is_some(),
        submitted.automated.is_some(),
        submitted.model_info.is_some(),
        submitted.autonomy.is_some(),
        submitted.skills.is_some(),
        submitted.experience_summary.is_some(),
        submitted.track_record.is_some(),
        submitted.badges_hidden.is_some(),
    ];
    COLUMNS
        .iter()
        .zip(carried)
        .filter_map(|(column, carried)| carried.then_some(*column))
        .collect()
}

/// **The save's write**: resolves `submitted` against the facts stored NOW — read inside the
/// caller's transaction, after the card write that locked the row — and writes only the columns it
/// touched. Returns what the card holds afterwards, as far as these facts go.
///
/// Two races this closes, both of which a resolve against an earlier read would lose:
///
/// - a reviewer's approval landing while the save was out screening. "Absent keeps what is stored"
///   kept the stored value AS IT WAS, and wrote it back over the approved bytes;
/// - a second writer — the console beside an Ever Ops workspace credential — setting the link while
///   this save was in flight. The stale copy had no link, so the save removed it, and the badge
///   with it.
///
/// A field the save carried but the screen HELD must arrive here as absent (`None`): a held value
/// is never written, and leaving its column untouched keeps whatever is live, approved or not.
///
/// D117's rule — the Operated mark needs the Ever Ops link — is judged again here, against the
/// fresh link: a body asking for the mark while a concurrent write removed the link is refused
/// rather than stored half-true.
///
/// # Errors
/// [`EverNowError::Invalid`] for a result that breaks the regime; [`EverNowError::Upstream`] on storage.
pub async fn apply(
    conn: &mut PgConnection,
    handle: &str,
    submitted: Submitted,
) -> Result<Operated> {
    let fresh = read(&mut *conn, handle).await?.unwrap_or_default();
    let columns = touched(&submitted);
    let resolved = resolve(&fresh, submitted)?;
    write_columns(conn, handle, &resolved, &columns).await?;
    Ok(resolved)
}

/// Writes all nine facts onto a card that exists, inside the caller's transaction — a fixture's and
/// a migration's write; a save goes through [`apply`], which writes only what it touched.
///
/// An UPDATE, for the reason [`crate::store::upsert_access`] gives: the caller writes the card first
/// in the same transaction, and that write has already moved the version — every one of these facts
/// that is public changes the card, and the card write is what says so.
///
/// # Errors
/// [`EverNowError::Invalid`] for facts that break the regime; [`EverNowError::Upstream`] on storage.
pub async fn write(conn: &mut PgConnection, handle: &str, facts: &Operated) -> Result<()> {
    write_columns(conn, handle, facts, &COLUMNS).await
}

/// The one UPDATE, narrowed to `columns`. Each `CASE` keeps the stored value for a column not in
/// the list, which is what lets a save leave alone what it did not carry — and an unreadable stored
/// value stay as it is rather than be rewritten as nothing.
async fn write_columns(
    conn: &mut PgConnection,
    handle: &str,
    facts: &Operated,
    columns: &[&str],
) -> Result<()> {
    validate(facts)?;
    if columns.is_empty() {
        return Ok(());
    }
    let link = facts.ever_ops_link.as_ref().map(to_json).transpose()?;
    let track = (!facts.track_record.is_empty())
        .then(|| to_json(&facts.track_record))
        .transpose()?;
    let skills = (!facts.skills.is_empty()).then(|| facts.skills.clone());
    sqlx::query(
        "UPDATE p_profiles.profile
            SET managed_by = CASE WHEN 'managed_by' = ANY($11) THEN $2 ELSE managed_by END,
                ever_ops_link = CASE WHEN 'ever_ops_link' = ANY($11) THEN $3::JSONB
                                   ELSE ever_ops_link END,
                automated = CASE WHEN 'automated' = ANY($11) THEN $4 ELSE automated END,
                model_info = CASE WHEN 'model_info' = ANY($11) THEN $5 ELSE model_info END,
                autonomy = CASE WHEN 'autonomy' = ANY($11) THEN $6 ELSE autonomy END,
                skills = CASE WHEN 'skills' = ANY($11) THEN $7 ELSE skills END,
                experience_summary = CASE WHEN 'experience_summary' = ANY($11) THEN $8
                                          ELSE experience_summary END,
                track_record = CASE WHEN 'track_record' = ANY($11) THEN $9::JSONB
                                    ELSE track_record END,
                badges_hidden = CASE WHEN 'badges_hidden' = ANY($11) THEN $10
                                     ELSE badges_hidden END,
                updated_at = now()
          WHERE handle = $1",
    )
    .bind(handle)
    .bind(facts.managed_by.as_deref())
    .bind(link)
    .bind(facts.automated)
    .bind(facts.model_info.as_deref())
    .bind(facts.autonomy.as_deref())
    .bind(skills)
    .bind(facts.experience_summary.as_deref())
    .bind(track)
    .bind(&facts.badges_hidden)
    .bind(columns)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

// The four approval writes below share one shape: re-validate the SUBMISSION's bytes (they have
// been waiting since the save, and the rule is the card's, not the queue's), write them onto the
// live card, and move the version — a field appearing changes what every representation shows
// (018 US6.1), which is the rule `members::publish_member` follows. Each returns whether a card was
// there to write onto: a seller whose card has gone leaves nothing to publish, which is a fact to
// report rather than an error.

/// Publishes an approved model line onto the live card — the effect of a `moderation.review`
/// approval.
///
/// # Errors
/// [`EverNowError::Invalid`] for bytes that break the rule; [`EverNowError::Upstream`] on storage.
pub async fn publish_model_info(
    conn: &mut PgConnection,
    handle: &str,
    value: &str,
    now: OffsetDateTime,
) -> Result<bool> {
    clean_text(value, "the model line", MAX_MODEL_INFO)?;
    let done = sqlx::query(
        "UPDATE p_profiles.profile
            SET model_info = $2, updated_at = $3, version = version + 1
          WHERE handle = $1",
    )
    .bind(handle)
    .bind(value)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(done.rows_affected() == 1)
}

/// Publishes an approved experience summary. See [`publish_model_info`].
///
/// # Errors
/// As [`publish_model_info`].
pub async fn publish_experience_summary(
    conn: &mut PgConnection,
    handle: &str,
    value: &str,
    now: OffsetDateTime,
) -> Result<bool> {
    clean_text(value, "the experience summary", MAX_EXPERIENCE)?;
    let done = sqlx::query(
        "UPDATE p_profiles.profile
            SET experience_summary = $2, updated_at = $3, version = version + 1
          WHERE handle = $1",
    )
    .bind(handle)
    .bind(value)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(done.rows_affected() == 1)
}

/// Publishes an approved skills list: the submission's JSON ([`skills_text`]), parsed and
/// re-validated.
///
/// # Errors
/// [`EverNowError::Invalid`] for content that is not a valid skills list; [`EverNowError::Upstream`].
pub async fn publish_skills(
    conn: &mut PgConnection,
    handle: &str,
    content: &str,
    now: OffsetDateTime,
) -> Result<bool> {
    let skills: Vec<String> = serde_json::from_str(content)
        .map_err(|_| EverNowError::invalid("the approved skills are not a list of skills"))?;
    validate_skills(&skills)?;
    let done = sqlx::query(
        "UPDATE p_profiles.profile
            SET skills = $2, updated_at = $3, version = version + 1
          WHERE handle = $1",
    )
    .bind(handle)
    .bind((!skills.is_empty()).then_some(skills))
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(done.rows_affected() == 1)
}

/// Publishes an approved track record: the submission's JSON ([`track_record_text`]), parsed and
/// re-validated.
///
/// # Errors
/// [`EverNowError::Invalid`] for content that is not a valid track record; [`EverNowError::Upstream`].
pub async fn publish_track_record(
    conn: &mut PgConnection,
    handle: &str,
    content: &str,
    now: OffsetDateTime,
) -> Result<bool> {
    let entries: Vec<TrackEntry> = serde_json::from_str(content)
        .map_err(|_| EverNowError::invalid("the approved track record is not a track record"))?;
    validate_track_record(&entries)?;
    let stored = (!entries.is_empty())
        .then(|| to_json(&entries))
        .transpose()?;
    let done = sqlx::query(
        "UPDATE p_profiles.profile
            SET track_record = $2::JSONB, updated_at = $3, version = version + 1
          WHERE handle = $1",
    )
    .bind(handle)
    .bind(stored)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(done.rows_affected() == 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link() -> EverOpsLink {
        EverOpsLink {
            instance_url: "https://ops-app.ever.co".to_owned(),
            kind: "agent".to_owned(),
            reference: "0192f0a1-7c3e-7d2a-9b1e-0a1b2c3d4e5f".to_owned(),
            provider_ref: "0192f0a1-7c3e-7d2a-9b1e-ffffffffffff".to_owned(),
        }
    }

    fn entry(project: &str, from: &str, to: Option<&str>) -> TrackEntry {
        TrackEntry {
            project: project.to_owned(),
            role: Some("Reviewer".to_owned()),
            operator: None,
            outcome: None,
            from: from.to_owned(),
            to: to.map(str::to_owned),
        }
    }

    fn refusal(facts: &Operated) -> String {
        validate(facts).unwrap_err().to_string()
    }

    /// Spec 031 A1 at the store: the mark without the link is refused in the dashboard's sentence.
    /// Control: with the link it is accepted.
    #[test]
    fn the_mark_needs_the_link() {
        let mut facts = Operated {
            managed_by: Some(EVER_OPS.to_owned()),
            ..Operated::default()
        };
        assert!(
            refusal(&facts)
                .contains("the Operated badge needs the Ever Ops link that operates this profile")
        );
        facts.ever_ops_link = Some(link());
        assert!(validate(&facts).is_ok());
        facts.managed_by = Some("ever-now-n".to_owned());
        assert!(refusal(&facts).contains("ever-ops"));
    }

    /// FR-008: a body that removes the link removes the mark; one that removes it and asks for the
    /// mark is refused; one that leaves the link alone keeps both.
    #[test]
    fn removing_the_link_removes_the_mark() {
        let stored = Operated {
            managed_by: Some(EVER_OPS.to_owned()),
            ever_ops_link: Some(link()),
            ..Operated::default()
        };
        let cleared = resolve(
            &stored,
            Submitted {
                ever_ops_link: Some(None),
                ..Submitted::default()
            },
        )
        .unwrap();
        assert_eq!(cleared.ever_ops_link, None);
        assert_eq!(cleared.managed_by, None);

        let contradiction = resolve(
            &stored,
            Submitted {
                ever_ops_link: Some(None),
                managed_by: Some(Some(EVER_OPS.to_owned())),
                ..Submitted::default()
            },
        );
        assert!(
            contradiction
                .unwrap_err()
                .to_string()
                .contains("needs the Ever Ops link")
        );

        let kept = resolve(&stored, Submitted::default()).unwrap();
        assert_eq!(kept, stored, "an absent field keeps what is stored");
    }

    #[test]
    fn a_link_is_an_origin_and_two_opaque_ids() {
        let mut facts = Operated {
            ever_ops_link: Some(link()),
            ..Operated::default()
        };
        assert!(validate(&facts).is_ok());
        for bad in [
            "http://ops-app.ever.co",
            "https://ops-app.ever.co/agents/7",
            "https://ops-app.ever.co?x=1",
            "https://user@ops.ever.co",
            "ops-app.ever.co",
            "ftp://ops-app.ever.co",
        ] {
            facts.ever_ops_link = Some(EverOpsLink {
                instance_url: bad.to_owned(),
                ..link()
            });
            assert!(refusal(&facts).contains("instance_url"), "{bad}");
        }
        // Plain http is refused on loopback too — no posture flag can open it — and the tests' own
        // Ever Ops stores as https on this machine, which is the control.
        for loopback in [
            "http://127.0.0.1:8991",
            "http://localhost:3000",
            "http://[::1]:80",
        ] {
            facts.ever_ops_link = Some(EverOpsLink {
                instance_url: loopback.to_owned(),
                ..link()
            });
            assert!(refusal(&facts).contains("instance_url"), "{loopback}");
            facts.ever_ops_link = Some(EverOpsLink {
                instance_url: loopback.replacen("http://", "https://", 1),
                ..link()
            });
            assert!(validate(&facts).is_ok(), "{loopback} over https");
        }
        facts.ever_ops_link = Some(EverOpsLink {
            kind: "robot".to_owned(),
            ..link()
        });
        assert!(refusal(&facts).contains("`agent`, `team` or `human`"));
        facts.ever_ops_link = Some(EverOpsLink {
            reference: "x".repeat(MAX_REF + 1),
            ..link()
        });
        assert!(refusal(&facts).contains("ref"));
        facts.ever_ops_link = Some(EverOpsLink {
            provider_ref: String::new(),
            ..link()
        });
        assert!(refusal(&facts).contains("provider_ref"));
    }

    #[test]
    fn an_instance_is_stored_as_its_origin() {
        let resolved = resolve(
            &Operated::default(),
            Submitted {
                ever_ops_link: Some(Some(EverOpsLink {
                    instance_url: " HTTPS://OPS-APP.Ever.co/ ".to_owned(),
                    ..link()
                })),
                ..Submitted::default()
            },
        )
        .unwrap();
        assert_eq!(
            resolved
                .ever_ops_link
                .map(|link| link.instance_url)
                .as_deref(),
            Some("https://ops-app.ever.co")
        );
    }

    #[test]
    fn the_caps_are_the_constants() {
        let mut facts = Operated {
            skills: (0..MAX_SKILLS).map(|i| format!("skill {i}")).collect(),
            track_record: (0..MAX_TRACK_RECORD)
                .map(|i| entry(&format!("Project {i}"), "2026-01", None))
                .collect(),
            model_info: Some("m".repeat(MAX_MODEL_INFO)),
            experience_summary: Some("e".repeat(MAX_EXPERIENCE)),
            ..Operated::default()
        };
        assert!(validate(&facts).is_ok(), "exactly at every cap is fine");
        facts.skills.push("one more".to_owned());
        assert!(refusal(&facts).contains(&MAX_SKILLS.to_string()));
        facts.skills.pop();
        facts.track_record.push(entry("One more", "2026-01", None));
        assert!(refusal(&facts).contains(&MAX_TRACK_RECORD.to_string()));
        facts.track_record.pop();
        facts.model_info = Some("m".repeat(MAX_MODEL_INFO + 1));
        assert!(refusal(&facts).contains("the model line"));
        facts.model_info = None;
        facts.experience_summary = Some("e".repeat(MAX_EXPERIENCE + 1));
        assert!(refusal(&facts).contains("the experience summary"));
    }

    #[test]
    fn skills_are_short_and_distinct() {
        assert!(
            validate_skills(&["Rust".to_owned(), "rust".to_owned()])
                .unwrap_err()
                .to_string()
                .contains("listed twice")
        );
        assert!(validate_skills(&["x".repeat(MAX_SKILL + 1)]).is_err());
        assert!(validate_skills(&["Rust".to_owned(), "Postgres".to_owned()]).is_ok());
    }

    #[test]
    fn an_engagement_has_a_project_and_real_months_in_order() {
        let check =
            |entry: TrackEntry| validate_track_record(&[entry]).err().map(|e| e.to_string());
        assert_eq!(check(entry("Audit", "2026-01", Some("2026-03"))), None);
        assert_eq!(
            check(entry("Audit", "2026-01", None)),
            None,
            "still running"
        );
        assert!(
            check(entry("", "2026-01", None))
                .unwrap()
                .contains("needs a project")
        );
        assert!(
            check(entry("Audit", "2026-13", None))
                .unwrap()
                .contains("not a month")
        );
        assert!(
            check(entry("Audit", "26-01", None))
                .unwrap()
                .contains("not a month")
        );
        assert!(
            check(entry("Audit", "2026-05", Some("2026-04")))
                .unwrap()
                .contains("before it starts")
        );
    }

    /// A6 at the store: a kind badge cannot be hidden. Control: `ops` and `automated` can.
    #[test]
    fn only_m_and_automated_can_be_switched_off() {
        for kind in ["human", "agent", "team"] {
            assert!(
                validate_badges_hidden(&[kind.to_owned()])
                    .unwrap_err()
                    .to_string()
                    .contains("cannot be switched off"),
                "{kind}"
            );
        }
        assert!(validate_badges_hidden(&["pro".to_owned()]).is_err());
        assert!(validate_badges_hidden(&["ops".to_owned(), "automated".to_owned()]).is_ok());
    }

    /// D50 §1: nothing here reads `kind`, so there is no kind to pass. The signature is the proof;
    /// this is its control — a person's card stores a link and a model line like anybody's.
    #[test]
    fn every_kind_may_state_every_fact() {
        let facts = Operated {
            managed_by: Some(EVER_OPS.to_owned()),
            ever_ops_link: Some(EverOpsLink {
                kind: "human".to_owned(),
                ..link()
            }),
            model_info: Some("none — a person".to_owned()),
            ..Operated::default()
        };
        assert!(validate(&facts).is_ok());
    }

    #[test]
    fn the_screened_texts_round_trip() {
        let skills = vec!["Rust".to_owned(), "SQL".to_owned()];
        let text = skills_text(&skills).unwrap();
        assert_eq!(text, r#"["Rust","SQL"]"#);
        assert_eq!(serde_json::from_str::<Vec<String>>(&text).unwrap(), skills);
        assert_eq!(skills_text(&[]), None);

        let record = vec![entry("Audit", "2026-01", None)];
        let text = track_record_text(&record).unwrap();
        assert_eq!(
            text,
            r#"[{"project":"Audit","role":"Reviewer","operator":null,"outcome":null,"from":"2026-01","to":null}]"#
        );
        assert_eq!(parse_track_record("t", Some(&text)), record);
        assert_eq!(track_record_text(&[]), None);
    }

    /// Every refusal a seller reads here is a sentence, and none names a ruling or a spec.
    #[test]
    fn no_refusal_carries_a_ruling_number() {
        let refusals = [
            refusal(&Operated {
                managed_by: Some(EVER_OPS.to_owned()),
                ..Operated::default()
            }),
            refusal(&Operated {
                autonomy: Some("free".to_owned()),
                ..Operated::default()
            }),
            refusal(&Operated {
                badges_hidden: vec!["agent".to_owned()],
                ..Operated::default()
            }),
            refusal(&Operated {
                track_record: vec![entry("Audit", "2026-05", Some("2026-04"))],
                ..Operated::default()
            }),
        ];
        for message in &refusals {
            assert!(
                !message.contains(" (D") && !message.contains("H16"),
                "{message}"
            );
            assert!(!message.contains("spec 0"), "{message}");
            assert!(message.len() > 30, "{message}");
        }
    }

    /// The vectors the web's reading is held to as well (`apps/web/src/board-filter.test.ts`):
    /// `hosts` pairs an input with the host it names (or nobody), `bidi` the inputs Node maps and
    /// this crate's UTS 46 refuses under the bidi rules.
    fn shared_vectors() -> (Vec<(String, Option<String>)>, Vec<String>) {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../tests/operator_hosts.json")).expect("json");
        let hosts = fixture["hosts"]
            .as_array()
            .expect("hosts")
            .iter()
            .map(|pair| {
                (
                    pair[0].as_str().expect("an input").to_owned(),
                    pair[1].as_str().map(str::to_owned),
                )
            })
            .collect();
        let bidi = fixture["bidi"]
            .as_array()
            .expect("bidi")
            .iter()
            .map(|input| input.as_str().expect("an input").to_owned())
            .collect();
        (hosts, bidi)
    }

    /// Spec 036 FR-002: every spelling of one operator is one host — the filter's input and the
    /// link's URL alike — and the controls name no operator at all. The spellings are the shared
    /// fixture's, counted, so a vector dropped on its way into either test fails here.
    #[test]
    fn every_spelling_of_one_operator_is_one_host() {
        let (hosts, bidi) = shared_vectors();
        assert_eq!(hosts.len(), 41, "the shared host vectors");
        assert_eq!(bidi.len(), 279, "the shared bidi vectors");
        for (input, host) in &hosts {
            assert_eq!(operator_host(input), *host, "{input:?}");
        }
        // The bidi rules are this crate's, so these name nobody here —
        // and the web, whose parser skips the rules, sends them as typed for this to decide.
        for input in &bidi {
            assert_eq!(operator_host(input), None, "{input:?}");
        }
        // A link of 300 bytes is a spelling too, and one byte more is not.
        let long_link = format!("https://www.ever.tech/{}", "p".repeat(278));
        assert_eq!(long_link.len(), MAX_OPERATOR_TEXT);
        assert_eq!(operator_host(&long_link).as_deref(), Some("ever.tech"));
        assert_eq!(
            operator_host(&format!("https://www.ever.tech/{}", "p".repeat(279))),
            None
        );
        // The DNS bound is on the HOST: 253 characters of name pass and 254 do not, whatever the
        // path beside them.
        let at_bound = format!(
            "{}.{}.{}.{}",
            "a".repeat(63),
            "b".repeat(63),
            "c".repeat(63),
            "d".repeat(61)
        );
        assert_eq!(at_bound.len(), MAX_OPERATOR_HOST);
        assert_eq!(operator_host(&at_bound).as_deref(), Some(at_bound.as_str()));
        assert_eq!(
            operator_host(&format!("https://{at_bound}/some/path")).as_deref(),
            Some(at_bound.as_str())
        );
        assert_eq!(operator_host(&format!("{at_bound}x")), None);
    }

    /// The host named names itself, so a canonical filter is a fixed
    /// point — the web's `308` lands once, and the API keys a host the way it echoed it. Over the
    /// shared vectors and every combination of prefix, host, suffix and scheme below. The control
    /// is the `www.` rule this replaced (one dropped, a second kept as part of the name), which is
    /// NOT idempotent on the same inputs — so the property can fail.
    #[test]
    fn the_host_named_names_itself() {
        let one_strip = |text: &str| {
            link_host(text).map(|(host, _)| {
                host.strip_prefix("www.")
                    .filter(|rest| !rest.is_empty())
                    .unwrap_or(&host)
                    .to_owned()
            })
        };
        let mut inputs: Vec<String> = shared_vectors().0.into_iter().map(|(i, _)| i).collect();
        for scheme in ["", "http://", "HTTPS://"] {
            for prefix in ["", "www.", "WWW.www.", "www.www.www."] {
                for host in [
                    "ever.tech",
                    "Bücher.example",
                    "a&b.example",
                    "under_score.example",
                    "203.0.113.7",
                    "[2001:db8::1]",
                    "www",
                ] {
                    for suffix in ["", ".", "..", "...", ":8080", "/path", "./x", "..:8080/x"] {
                        inputs.push(format!("{scheme}{prefix}{host}{suffix}"));
                    }
                }
            }
        }
        let mut named = 0;
        for input in &inputs {
            if let Some(host) = operator_host(input) {
                named += 1;
                assert_eq!(
                    operator_host(&host).as_deref(),
                    Some(host.as_str()),
                    "{input:?}"
                );
            }
        }
        assert!(named > 300, "{named} of {} named a host", inputs.len());
        // The control: the old reading moves on a second pass.
        let moved = inputs
            .iter()
            .filter(|input| {
                one_strip(input).is_some_and(|host| one_strip(&host).as_deref() != Some(&host))
            })
            .count();
        assert!(moved > 0, "the one-strip reading was idempotent too");
    }

    /// Nothing lower-cases ahead of the `url` crate, so the one authority on a
    /// host's spelling is its UTS 46 mapping — typed into the filter or stored as a link, a host
    /// with capitals outside ASCII is the host the crate maps it to. The control is that a mapping
    /// happened at all (an ASCII `xn--` label, not the typed text), so the equality is not two
    /// unmapped strings agreeing.
    #[test]
    fn the_host_is_the_url_crates_own_mapping() {
        for typed in [
            "ΣΊΣΥΦΟΣ.example",
            "STRAẞE.example",
            "İSTANBUL.example",
            "ǄEMAL.example",
        ] {
            let mapped = url::Url::parse(&format!("http://{typed}"))
                .unwrap()
                .host_str()
                .unwrap()
                .to_owned();
            assert!(
                mapped.starts_with("xn--") && mapped.is_ascii(),
                "{typed}: {mapped}"
            );
            assert_eq!(
                operator_host(typed).as_deref(),
                Some(mapped.as_str()),
                "{typed}"
            );
            assert_eq!(
                operator_host(&format!("https://{typed}/")).as_deref(),
                Some(mapped.as_str()),
                "{typed} as a link"
            );
        }
    }

    /// A published `operating_org` link with no label, as a card holds it.
    fn operating(url: &str) -> crate::store::LinkRow {
        crate::store::LinkRow {
            id: "l1".to_owned(),
            kind: OPERATING_ORG.to_owned(),
            url: url.to_owned(),
            label: None,
            verified_at: None,
            verified_provider: None,
            verified_subject: None,
            verified_login: None,
            clicks: 0,
            published_at: Some(OffsetDateTime::UNIX_EPOCH),
        }
    }

    /// The card's "operated by" line and the filter cannot disagree. For every
    /// link, the host the line names (port dropped) is the filter's key for that link, and a link
    /// the filter cannot key names no host on the line. The control: a labelled link still shows
    /// its label, which the filter never reads.
    #[test]
    fn the_cards_line_and_the_filter_read_one_url_one_way() {
        let long_link = format!("https://www.ever.tech/{}", "p".repeat(278));
        for url in [
            "https://www.ever.tech/",
            "https://ever.tech./about",
            "http://ever.tech:8443/x",
            "https://Bücher.example/",
            "https://ΣΊΣΥΦΟΣ.example/",
            "https://203.0.113.7/",
            "https://[2001:db8::1]/",
            long_link.as_str(),
        ] {
            let line = operated_by("agent", &[operating(url)]).expect("a line");
            let host = operator_host(url).expect("a key");
            assert_eq!(
                operator_host(&line.name).as_deref(),
                Some(host.as_str()),
                "{url}"
            );
        }
        let too_long = format!("https://{}.example/", "a".repeat(250));
        assert_eq!(operator_host(&too_long), None);
        assert_eq!(operated_by("team", &[operating(&too_long)]), None);
        let mut labelled = operating("https://www.ever.tech/");
        labelled.label = Some("Ever Tech".to_owned());
        assert_eq!(operated_by("team", &[labelled]).unwrap().name, "Ever Tech");
    }
}
