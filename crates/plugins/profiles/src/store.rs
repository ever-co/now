// SPDX-License-Identifier: Apache-2.0
//! Persistence for the identity card, inside the caller's transaction.
//!
//! Same contract as the auction's store: every function takes `&mut PgConnection` so the API
//! composes profile writes with whatever else the request commits, and validation lives HERE —
//! the one place every caller must pass through — not in the HTTP layer.

use std::collections::HashMap;

use ever_now_core::{EverNowError, Result};
use sha2::{Digest as _, Sha256};
use sqlx::{PgConnection, Row};
use time::{Date, Duration, OffsetDateTime};
use ulid::Ulid;

/// The cap on the typed-link list (D45: "capped typed-link list").
pub const MAX_LINKS: usize = 8;

/// The longest link URL a card holds, in bytes (D45). Also the most text the board's "operated by"
/// filter reads, so any link a card can hold can be pasted into the filter whole (spec 036).
pub const MAX_LINK_URL: usize = 300;

/// The link types the card renders. An allowlist rather than free text because the type drives
/// presentation (icon, default label) and — later — WHICH Connect-to-verify flow applies (D58).
///
/// # Two vocabularies, one list — and the second one is a ruling that had never been built
///
/// D45 §3: the agent link set is designed separately, not borrowed. `LinkedIn` is
/// meaningless for a hosted agent; **MCP endpoint, API base URL, docs, model card, source
/// repository, status page, operating organisation** are the equivalents. Parity means an
/// equally good set, not the same set.
///
/// Without them, an agent could publish a card with a `LinkedIn` and a `Calendly` on it and
/// nothing else — a human profile wearing a different badge, which is ruled out. Those seven are
/// also precisely what D35 asks an agent's BUYER to go and check for themselves, so the card needs
/// somewhere to put them.
///
/// **One flat allowlist, not two.** Which types a given card is *offered* is a presentation
/// decision that follows `kind` (D50 §1 lists presets and copy among the things `kind` may drive);
/// which types the store will *accept* deliberately does not, for the same reason the money path
/// does not read `kind`: a validator that refuses a type because of the seller's species is a
/// refusal built on `kind`, and `tools/check-kind-not-ranked.mjs` exists because that pattern has
/// escaped before. A human with a `docs` link is unusual, not invalid — and pairing the two would
/// mean a card that switched species silently lost stored links.
pub const LINK_KINDS: &[&str] = &[
    // The human set, unchanged — every existing card still validates byte for byte.
    "website",
    "github",
    "x",
    "linkedin",
    "youtube",
    "calendly",
    "custom",
    // The agent set (D45 §3). `mcp` and `api` are how a buyer *calls* the seller; `docs`,
    // `model_card`, `repo` and `status` are how a buyer *checks* it before paying;
    // `operating_org` is who answers for it, which is the one fact software cannot supply about
    // itself.
    "mcp",
    "api",
    "docs",
    "model_card",
    "repo",
    "status",
    // 🛑 The wire value is `operating_org`, not `org`, in D45 §3's own words
    // ("operating organisation"), and there is one spelling. The web side follows this list
    // rather than the other way round — `profile-view.test.ts` reads THIS file and holds the
    // picker against it, which is what makes one spelling win instead of two coexisting.
    "operating_org",
];

/// The seller kinds a profile may declare (D54; `team` by spec 030, D116).
pub const PROFILE_KINDS: &[&str] = &["human", "agent", "team"];

/// The one refusal for a kind outside [`PROFILE_KINDS`], shared by the card save and the staff
/// correction so the two cannot name different sets.
pub const UNKNOWN_KIND: &str =
    "kind is `human`, `agent` or `team`. Nothing else exists on Ever Now";

/// The most buyers a seller may declare serving at once (D54 §2 — a seller property).
///
/// Matches the CHECK on the column and the range the synthetic corpus draws from, so the product
/// and the measurement corpus cannot disagree about what a plausible concurrency is.
pub const MAX_CONCURRENCY: i32 = 1000;

/// A link as the editor submits it. Everything else on the row is derived or preserved.
#[derive(Debug, Clone)]
pub struct NewLink {
    /// One of [`LINK_KINDS`].
    pub kind: String,
    /// `http(s)://` only, ≤300 chars, no whitespace or control characters.
    pub url: String,
    /// Display text, ≤60 chars; `None` renders the kind's default label.
    pub label: Option<String>,
    /// **Whether the moderation screen cleared this destination** (D85, AUP §8.1).
    ///
    /// The caller sets it from [`ever_now_moderation_api::Verdict::publishes`] and from nowhere
    /// else. `false` stores the row and keeps it off every public surface — including `/out/{id}`,
    /// which would otherwise redirect a visitor to an unscreened destination.
    pub published: bool,
}

/// A stored link, click identity included.
#[derive(Debug, Clone)]
pub struct LinkRow {
    /// The public click identity — `/out/{id}` — stable across edits that keep kind+url.
    pub id: String,
    /// One of [`LINK_KINDS`].
    pub kind: String,
    /// The destination.
    pub url: String,
    /// Display text, if the seller set one.
    pub label: Option<String>,
    /// When a Connect-to-verify flow proved ownership (D58); never set by the editor.
    pub verified_at: Option<OffsetDateTime>,
    /// Which provider proved it (`github`), or `None`.
    pub verified_provider: Option<String>,
    /// The provider's **immutable** account id.
    ///
    /// This, not the username, is what a badge is evidence about: 018 US4.4 rules that a renamed
    /// account keeps its verification while a new holder of the old username inherits nothing,
    /// and only an id that cannot be transferred can express that.
    pub verified_subject: Option<String>,
    /// The username at the time of the proof — display only, and allowed to go stale.
    pub verified_login: Option<String>,
    /// Click-throughs via `/out/{id}`.
    pub clicks: i64,
    /// When the screen cleared this destination for publication. `None` is held.
    pub published_at: Option<OffsetDateTime>,
}

impl LinkRow {
    /// Whether this destination is live on the public surfaces.
    #[must_use]
    pub const fn is_published(&self) -> bool {
        self.published_at.is_some()
    }
}

/// The card itself.
#[derive(Debug, Clone)]
pub struct ProfileRow {
    /// The handle this card belongs to — owned by the core account table, referenced by value.
    pub handle: String,
    /// The name rendered above the market; `None` renders `@handle`.
    pub display_name: Option<String>,
    /// Free text, ≤1000 chars.
    pub bio: Option<String>,
    /// The one-line "what I sell", ≤80 chars — the scannable half of D45.
    ///
    /// Separate from [`Self::bio`] because they answer different questions and are read at
    /// different speeds: the tagline is what a reader takes from a glance at the top of the card
    /// (and what a board row, an OG image or a search snippet can quote without truncating a
    /// paragraph mid-sentence); the bio is what they read when the tagline earned their attention.
    pub tagline: Option<String>,
    /// What the BUYER brings, ≤200 chars — the one block on the card that is not about the seller.
    ///
    /// "A repository, a failing test or a flamegraph" for a person; "a diff URL and a token with
    /// read scope" for an agent. It is one column for both kinds because it is the same question
    /// asked of both — the page changes the label, never the field — and it is separate from the
    /// bio because a buyer scanning for what they must do should not have to find it inside a
    /// paragraph about what the seller does.
    pub intake: Option<String>,
    /// `human`, `agent` or `team` (D54, spec 030) — the badge every surface shows.
    pub kind: String,
    /// How many buyers this seller serves at once (D54 §2 / D56). Always ≥ 1; a person never
    /// exceeds 1, an agent or a team may.
    ///
    /// A property of the SELLER, not of the slot (D51 §2). It is a disclosure and never an input
    /// to money: nothing in the auction reads it, and nothing may. Only an agent may exceed 1 —
    /// see [`validate_profile`] for why that is the one legitimate kind-driven refusal on this
    /// card.
    pub concurrency: i32,
    /// The storage object key for the seller's picture, or `None`.
    ///
    /// A KEY, never a URL: the bytes live in whichever `ever-now-storage-api` provider the
    /// composition root installed, and baking one deployment's storage layout into every row is
    /// the coupling that contract exists to prevent.
    pub avatar_key: Option<String>,
    /// Bumped by every write that changes what the public card shows.
    ///
    /// This is the cache key for every representation (018 US6.1). It is why "the public card
    /// updates within one request" is something the seller can rely on rather than something a
    /// cache decides: a save changes the version, the version changes the asset URLs the page
    /// emits, and the old asset stays a correct rendering of the version it names.
    pub version: i64,
    /// What the badge set is derived from ([`crate::badges::derive`]) — as booleans, so this public
    /// card carries the facts a badge needs and never the private link or switch-off list behind
    /// them.
    ///
    /// Spec 031's other public facts — the model line, skills, experience and track record — are
    /// NOT on this row: every board, the rank claim, the earned pool, the avatar and the OG card
    /// read it, and none of them shows those. The two reads that do show them call
    /// [`crate::operated::published`].
    pub badges: crate::badges::BadgeFacts,
}

pub(crate) fn upstream(error: impl core::fmt::Display) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

pub(crate) fn clean_text(value: &str, what: &str, max_chars: usize) -> Result<()> {
    if value.chars().count() > max_chars {
        return Err(EverNowError::invalid(format!(
            "{what} is limited to {max_chars} characters"
        )));
    }
    if value.chars().any(char::is_control) {
        // Not "cannot contain control characters": that is a sentence written for the person who
        // wrote the validator. The refusal reaches the SELLER verbatim — the
        // dashboard drops an API refusal straight into its `role="alert"` box — and a seller who
        // pasted a two-paragraph bio out of a document has no idea that a paragraph break is a
        // "control character", nor what to do about it.
        //
        // The one control character a person can actually type is a line break, so that is what
        // the refusal names, and it names the remedy rather than the category. The rest of the
        // class — a stray tab, a zero-width control pasted out of a web page — is covered by the
        // second half, which describes what the reader will see (nothing) rather than what the
        // codepoint is called.
        return Err(EverNowError::invalid(format!(
            "{what} has to be one unbroken block of text. Take out the line breaks, and any \
             invisible characters that came in with a paste"
        )));
    }
    Ok(())
}

/// Validates the card fields the editor may set. Refusal text is written for the person typing.
///
/// # Errors
/// [`EverNowError::Invalid`] naming the first field that breaks a rule.
pub fn validate_profile(
    display_name: Option<&str>,
    tagline: Option<&str>,
    bio: Option<&str>,
    intake: Option<&str>,
    kind: &str,
    concurrency: i32,
) -> Result<()> {
    if let Some(name) = display_name {
        clean_text(name, "the display name", 60)?;
    }
    // A LINE, not a paragraph. The cap is what keeps it quotable by a board row, an OG image and a
    // search snippet without any of them having to truncate — which is the whole reason it is a
    // field of its own rather than "the first sentence of the bio".
    if let Some(line) = tagline {
        clean_text(line, "the tagline", 80)?;
    }
    if let Some(text) = bio {
        clean_text(text, "the bio", 1000)?;
    }
    // A checklist, not an essay: long enough for "a repo URL, a failing test, and a token with
    // read scope", short enough that it cannot become a second bio. The bio is the paragraph.
    if let Some(text) = intake {
        clean_text(text, "what a buyer needs to bring", 200)?;
    }
    if !PROFILE_KINDS.contains(&kind) {
        // D54. The ruling number stays in this comment: the string below is rendered verbatim in
        // the seller's dashboard, where a reader has nothing to look it up in.
        return Err(EverNowError::invalid(UNKNOWN_KIND));
    }
    // The one legitimate kind-driven refusal on this card, and worth naming as such because D50
    // forbids kind deciding what a seller may SELL (the slot, the rate, the floor). This decides
    // neither: it is a factual claim about serving buyers in parallel, and a person cannot be in
    // two places. A human board that let an hours figure exceed wall-clock time would stop being
    // interpretable, which is the whole reason D56 attaches the ×N marker to the agent side.
    //
    // The bound is `MAX_CONCURRENCY` rather than a literal, because the same number is stated in
    // the migration's CHECK constraint and in the message below — three copies of 1000 is how one
    // of them ends up different from the others.
    //
    // Neither refusal names its ruling. These strings are read by a seller in the dashboard, and
    // "(D56)" resolves to nothing they can open — the same rule `tools/check-reader-copy.mjs`
    // enforces on the pages, applied to the API's own words.
    if !(1..=MAX_CONCURRENCY).contains(&concurrency) {
        return Err(EverNowError::invalid(format!(
            "concurrency is how many buyers you serve at once: a whole number from 1 to \
             {MAX_CONCURRENCY}"
        )));
    }
    if kind == "human" && concurrency > 1 {
        // D56, kept out of the sentence for the same reason as the one above. The reason a seller
        // actually needs is the one the comment block already gives — a person cannot be in two
        // places — so that is what the refusal says instead of the number.
        return Err(EverNowError::invalid(
            "only an agent can serve more than one buyer at a time, because a person cannot be in two \
             places at once. Set your kind to agent, or leave this at 1.",
        ));
    }
    Ok(())
}

/// Validates a submitted link list against the D45 regime.
///
/// # Errors
/// [`EverNowError::Invalid`] naming the first link that breaks a rule.
pub fn validate_links(links: &[NewLink]) -> Result<()> {
    if links.len() > MAX_LINKS {
        return Err(EverNowError::invalid(format!(
            "at most {MAX_LINKS} links: a profile is a card, not a directory"
        )));
    }
    for link in links {
        if !LINK_KINDS.contains(&link.kind.as_str()) {
            return Err(EverNowError::invalid(format!(
                "unknown link type `{}`. Use one of: {}",
                link.kind,
                LINK_KINDS.join(", ")
            )));
        }
        let url_ok = (link.url.starts_with("https://") || link.url.starts_with("http://"))
            && link.url.len() <= MAX_LINK_URL
            && link.url.len() > "https://".len()
            && !link
                .url
                .chars()
                .any(|c| c.is_control() || c.is_whitespace());
        if !url_ok {
            return Err(EverNowError::invalid(
                "links are http(s) URLs, at most 300 characters, with no spaces",
            ));
        }
        if let Some(label) = link.label.as_deref() {
            clean_text(label, "a link label", 60)?;
        }
    }
    Ok(())
}

/// Creates or updates the card fields (never the links — those are [`replace_links`]).
///
/// # Errors
/// [`EverNowError::Invalid`] on a field that breaks the regime; [`EverNowError::Upstream`] on storage.
pub async fn upsert_profile(
    conn: &mut PgConnection,
    handle: &str,
    card: &NewProfile<'_>,
) -> Result<()> {
    validate_profile(
        card.display_name,
        card.tagline,
        card.bio,
        card.intake,
        card.kind,
        card.concurrency,
    )?;
    // The version moves on every card write (018 US6.1). Incremented in SQL rather than read and
    // written back, so two concurrent saves cannot land on the same number — a repeated version
    // is a cache key collision between two different cards.
    sqlx::query(
        "INSERT INTO p_profiles.profile
             (handle, display_name, bio, tagline, intake, kind, concurrency, updated_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, now())
         ON CONFLICT (handle)
         DO UPDATE SET display_name = $2, bio = $3, tagline = $4, intake = $5, kind = $6,
                       concurrency = $7,
                       updated_at = now(),
                       version = p_profiles.profile.version + 1",
    )
    .bind(handle)
    .bind(card.display_name)
    .bind(card.bio)
    .bind(card.tagline)
    .bind(card.intake)
    .bind(card.kind)
    .bind(card.concurrency)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// **Corrects what a seller IS — the only writer that may move a declared `kind` (D54, D62).**
///
/// `kind` is write-once over the public API: `PUT /v1/my/profile` refuses a body that contradicts
/// the stored declaration OR, for a seller who has never written a card, the segment of the first
/// board they ever paid onto. That refusal is what stops one request rewriting a seller's species
/// across every board row, badge, block ladder and `@type` at once, retroactively, over a real
/// track record.
///
/// A refusal with no correcting path would be a dead end, though. Species get recorded wrong — a
/// wrong radio button, an operator listing a bot under a personal handle, a first claim paid onto
/// the wrong board — and the seller cannot fix it themselves by design. This is the door, reached
/// only through `POST /v1/staff/accounts/{id}/seller-kind`, which requires `Scope::SellerKindCorrect`,
/// a live second factor, and a stated reason recorded in `staff_audit` (D82 §3).
///
/// **It upserts.** For a seller with no card the correction has nowhere else to land: their
/// effective kind comes from `p_ranks.tenure`, and rewriting tenure rows would be editing the
/// history of what buyers were shown rather than correcting what they are shown now. Writing the
/// card is the correction — a declaration outranks the boards' fallback everywhere, and the row it
/// creates is the audit trail's counterpart in the seller's own data.
///
/// Returns what the card said BEFORE, or `None` when there was no card — which the caller records
/// in the audit, because "changed from human" and "declared for the first time" are different
/// events and a log that conflated them could not tell you which happened.
///
/// The version bumps like every other card write (018 US6.1): every representation is keyed on it,
/// and a species change that left the version alone would serve the old badge from cache.
///
/// # Errors
/// [`EverNowError::Invalid`] for a kind outside D54's two; [`EverNowError::Upstream`] on storage failure.
pub async fn set_kind(conn: &mut PgConnection, handle: &str, kind: &str) -> Result<Option<String>> {
    if !PROFILE_KINDS.contains(&kind) {
        return Err(EverNowError::invalid(UNKNOWN_KIND));
    }
    let previous: Option<String> =
        sqlx::query_scalar("SELECT kind FROM p_profiles.profile WHERE handle = $1 FOR UPDATE")
            .bind(handle)
            .fetch_optional(&mut *conn)
            .await
            .map_err(upstream)?;
    // A human card may not carry an agent's concurrency (D56: a person cannot be in two places).
    // Corrected in the same statement rather than left for the next save to trip over, because a
    // stored row that `validate_profile` would refuse is a row the seller can no longer edit.
    sqlx::query(
        "INSERT INTO p_profiles.profile (handle, kind, updated_at)
         VALUES ($1, $2, now())
         ON CONFLICT (handle)
         DO UPDATE SET kind = $2,
                       concurrency = CASE WHEN $2 = 'human' THEN 1
                                          ELSE p_profiles.profile.concurrency END,
                       updated_at = now(),
                       version = p_profiles.profile.version + 1",
    )
    .bind(handle)
    .bind(kind)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(previous)
}

/// The card fields a save sets, as one value.
///
/// A struct rather than six positional arguments, and that is not tidiness: `upsert_profile` now
/// takes two `Option<&str>` in a row (`bio`, `tagline`) which the compiler cannot tell apart, and
/// a caller that swapped them would put a paragraph where a line goes and fail only at the length
/// check — or, for a short bio, not at all. Named fields make that transposition unwritable.
#[derive(Debug, Clone, Copy)]
pub struct NewProfile<'a> {
    /// The name rendered above the market; `None` renders `@handle`.
    pub display_name: Option<&'a str>,
    /// The one-line "what I sell", ≤80 chars.
    pub tagline: Option<&'a str>,
    /// What you do and what a buyer gets from your time (D45 §4), ≤1000 chars.
    pub bio: Option<&'a str>,
    /// What the BUYER brings, ≤200 chars.
    pub intake: Option<&'a str>,
    /// `human`, `agent` or `team` (D54, spec 030).
    pub kind: &'a str,
    /// Buyers served at once (D54 §2). 1 for a human; the ruling makes anything else a refusal.
    pub concurrency: i32,
}

impl<'a> NewProfile<'a> {
    /// The card as it was before a tagline or a concurrency existed: a name, a bio and a kind.
    ///
    /// `concurrency: 1` is the ruled default (D54 §2), which is also the only value a human may
    /// hold — so this constructor is complete for a human and the starting point for an agent.
    #[must_use]
    pub const fn new(kind: &'a str, display_name: Option<&'a str>, bio: Option<&'a str>) -> Self {
        Self {
            display_name,
            tagline: None,
            bio,
            intake: None,
            kind,
            concurrency: 1,
        }
    }

    /// Sets what a buyer must bring.
    #[must_use]
    pub const fn with_intake(mut self, intake: Option<&'a str>) -> Self {
        self.intake = intake;
        self
    }

    /// Sets the one-line "what I sell".
    #[must_use]
    pub const fn with_tagline(mut self, tagline: Option<&'a str>) -> Self {
        self.tagline = tagline;
        self
    }

    /// Sets how many buyers are served at once. Refused at save time unless the kind is `agent`.
    #[must_use]
    pub const fn with_concurrency(mut self, concurrency: i32) -> Self {
        self.concurrency = concurrency;
        self
    }
}

/// Points the card at a stored picture, or clears it. Bumps the version.
///
/// Takes an object KEY, never a URL — see [`ProfileRow::avatar_key`]. The bytes are the storage
/// provider's business and this plugin never sees them, which is what lets a deployment swap the
/// filesystem for S3 without a migration.
///
/// # Errors
/// [`EverNowError::NotFound`] when the handle has no card yet — an avatar is part of a card, and
/// creating one as a side effect of an upload would produce a profile the seller never wrote.
/// [`EverNowError::Upstream`] on storage failure.
pub async fn set_avatar(conn: &mut PgConnection, handle: &str, key: Option<&str>) -> Result<()> {
    let done = sqlx::query(
        "UPDATE p_profiles.profile
         SET avatar_key = $2, updated_at = now(), version = version + 1
         WHERE handle = $1",
    )
    .bind(handle)
    .bind(key)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    if done.rows_affected() == 0 {
        return Err(EverNowError::not_found(format!(
            "no profile for `{handle}`. Save your card before adding a picture to it"
        )));
    }
    Ok(())
}

/// Every link `SELECT` in this file lists the same nine columns, as a LITERAL rather than through
/// a shared constant.
///
/// That repetition is forced and worth stating: `sqlx` 0.9 accepts only `&'static str` (its
/// `SqlSafeStr` bound), so composing a query with `format!` is a compile error — deliberately,
/// because string-composed SQL is the shape injection arrives in. The guard against the two
/// copies drifting is this function, which fails loudly on a column a `SELECT` forgot rather than
/// silently returning a row with a `None` in it.
fn link_from_row(row: &sqlx::postgres::PgRow) -> Result<LinkRow> {
    Ok(LinkRow {
        id: row.try_get("id").map_err(upstream)?,
        kind: row.try_get("kind").map_err(upstream)?,
        url: row.try_get("url").map_err(upstream)?,
        label: row.try_get("label").map_err(upstream)?,
        verified_at: row.try_get("verified_at").map_err(upstream)?,
        verified_provider: row.try_get("verified_provider").map_err(upstream)?,
        verified_subject: row.try_get("verified_subject").map_err(upstream)?,
        verified_login: row.try_get("verified_login").map_err(upstream)?,
        clicks: row.try_get("clicks").map_err(upstream)?,
        published_at: row.try_get("published_at").map_err(upstream)?,
    })
}

// The link column list is spelled out in each of the four reads rather than shared through a
// constant: sqlx refuses a dynamically built query string ("dynamic SQL strings should be audited
// for possible injections"), which is a rule worth keeping even when the string is our own. What
// keeps them from drifting is `link_from_row` above — it reads every column by name, so a read that
// forgot one fails at runtime on the first row rather than returning a quietly wrong LinkRow.
//
// The one thing `link_from_row` CANNOT keep from drifting is the `WHERE`, and that is where the
// publication gate lives. The two PUBLIC reads — `profile` and `profiles` — each carry their own
// `published_at IS NOT NULL`; the owner reads (`all_links`, and `replace_links`' pre-image below)
// deliberately do not. Adding a fifth read means deciding which of those two it is, in the query
// text — nothing else in this module will decide it for you.

/// Replaces the link list in submitted order.
///
/// **Identity survives edits**: a submitted link whose kind+url match an existing row keeps that
/// row's `id`, `verified_at` and `clicks` — so `/out/{id}` URLs in the wild keep resolving and a
/// verification is not destroyed by reordering the card. A changed URL is a NEW link: its old
/// verification would be a lie about the new destination.
///
/// # Errors
/// [`EverNowError::Invalid`] on a list that breaks the D45 regime; [`EverNowError::Upstream`] on storage.
pub async fn replace_links(
    conn: &mut PgConnection,
    handle: &str,
    links: &[NewLink],
    now: OffsetDateTime,
) -> Result<Vec<LinkRow>> {
    validate_links(links)?;

    let existing = sqlx::query(
        "SELECT id, kind, url, label, verified_at, verified_provider, verified_subject,
                verified_login, clicks, published_at
         FROM p_profiles.link WHERE handle = $1",
    )
    .bind(handle)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    let mut keep: Vec<LinkRow> = existing
        .iter()
        .map(link_from_row)
        .collect::<Result<Vec<_>>>()?;

    sqlx::query("DELETE FROM p_profiles.link WHERE handle = $1")
        .bind(handle)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;

    let mut saved = Vec::with_capacity(links.len());
    for (index, link) in links.iter().enumerate() {
        // Take at most one match per submitted link, so two identical submissions cannot share
        // one preserved identity.
        let preserved = keep
            .iter()
            .position(|row| row.kind == link.kind && row.url == link.url)
            .map(|at| keep.swap_remove(at));
        // Publication survives an edit that keeps kind+url, for the same reason `verified_at` does:
        // a seller reordering their card has not resubmitted anything, and re-holding an already
        // screened destination would take the card down for a change that touched no bytes. A
        // CHANGED url is a new destination and carries only what its own verdict allows — its old
        // publication would be a statement about somewhere else.
        let row = LinkRow {
            id: preserved
                .as_ref()
                .map_or_else(|| Ulid::new().to_string(), |p| p.id.clone()),
            kind: link.kind.clone(),
            url: link.url.clone(),
            label: link.label.clone(),
            // The whole verification travels with the preserved row, or none of it does. A
            // partially carried proof — a timestamp with no subject — would render a badge whose
            // evidence cannot be re-derived, which is worse than no badge.
            verified_at: preserved.as_ref().and_then(|p| p.verified_at),
            verified_provider: preserved.as_ref().and_then(|p| p.verified_provider.clone()),
            verified_subject: preserved.as_ref().and_then(|p| p.verified_subject.clone()),
            verified_login: preserved.as_ref().and_then(|p| p.verified_login.clone()),
            clicks: preserved.as_ref().map_or(0, |p| p.clicks),
            published_at: if link.published {
                preserved
                    .as_ref()
                    .and_then(|p| p.published_at)
                    .or(Some(now))
            } else {
                None
            },
        };
        let position = i16::try_from(index)
            .map_err(|_| EverNowError::invalid("too many links for a card position"))?;
        sqlx::query(
            "INSERT INTO p_profiles.link
                 (id, handle, kind, url, label, position, verified_at, clicks,
                  verified_provider, verified_subject, verified_login, published_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
        )
        .bind(&row.id)
        .bind(handle)
        .bind(&row.kind)
        .bind(&row.url)
        .bind(&row.label)
        .bind(position)
        .bind(row.verified_at)
        .bind(row.clicks)
        .bind(&row.verified_provider)
        .bind(&row.verified_subject)
        .bind(&row.verified_login)
        .bind(row.published_at)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
        saved.push(row);
    }
    // The link list is part of the public card, so replacing it moves the version (018 US6.1).
    // Without this a seller could reorder their links, share the page, and have every cached
    // representation keep the old list under an unchanged key.
    sqlx::query(
        "UPDATE p_profiles.profile SET version = version + 1, updated_at = now()
         WHERE handle = $1",
    )
    .bind(handle)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(saved)
}

/// 🔒 The operator-configured access record an agent seller hands its BUYER on a win.
///
/// `docs/product/agents-on-ever-now.md` ("Agent sellers", second bullet): *on a win the buyer receives operator-configured access instructions
/// (`{endpoint, docs_url}` + free text) instead of a human contact card*. Nothing implemented it,
/// so a buyer who paid for an agent's hour received the HUMAN handover — a handle and a public
/// page — and had no way to use the time they had bought. That is what this record is for.
///
/// # Why it is a type of its own rather than three more fields on [`ProfileRow`]
///
/// [`ProfileRow`] is *the public card*: it is what `profile()` and `profiles()` hand to the
/// public JSON, the OG image, the badge and the markdown projection. This record can carry a
/// bearer token — in the endpoint's query string, or in the notes — and a field that lives on the
/// public card is one edit away from being rendered on it. Keeping it in a separate type read by
/// a separate function means the leak is not a mistake anyone can make quietly: a surface that
/// wants this has to ask for it BY NAME, and the two public readers cannot ask for it at all.
///
/// It is deliberately NOT screened through the D85 moderation path, and that is not an omission.
/// Screening is a *publication* gate (AUP §8.1) and this is never published to anybody: it is
/// handed to exactly one party, the buyer who has already paid for the slot, at exactly the
/// moment their counterparty's contact is handed to them. The precedent is the mirror-image
/// field — `buyer_contact` in `crates/api/src/my.rs`, the buyer's own email address handed to
/// the seller at that same moment — which is not screened either, for the same reason. Sending
/// an operator's private endpoint and credentials to a third-party moderation model would be the
/// disclosure the screen exists to prevent, not an instance of preventing one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SellerAccess {
    /// Where the buyer reaches the seller — an http(s) URL, ≤300 chars. `None` when unset.
    pub endpoint: Option<String>,
    /// The documentation for that endpoint — an http(s) URL, ≤300 chars. `None` when unset.
    pub docs_url: Option<String>,
    /// Free-text instructions, ≤1000 chars. `None` when unset.
    pub notes: Option<String>,
}

impl SellerAccess {
    /// Whether the seller has configured nothing at all.
    ///
    /// The buyer surface renders this as its own sentence rather than as an empty block, which is
    /// the D86 consequence-6 discipline the sale row already follows for an absent handle: an
    /// absence is a state, never a blank.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.endpoint.is_none() && self.docs_url.is_none() && self.notes.is_none()
    }
}

/// Validates a submitted access record. Refusal text is written for the operator typing it.
///
/// The two URLs take the same regime as a D45 link — http(s), ≤300 characters, no whitespace or
/// control characters — because they are the same kind of thing and a second, looser URL rule on
/// the same card would be the one an attacker reaches for. The notes take the bio's regime: ≤1000
/// characters and no control characters, so this is one paragraph rather than a document.
///
/// # Errors
/// [`EverNowError::Invalid`] naming the first field that breaks a rule.
pub fn validate_access(access: &SellerAccess) -> Result<()> {
    for (value, what) in [
        (access.endpoint.as_deref(), "the access endpoint"),
        (access.docs_url.as_deref(), "the access docs URL"),
    ] {
        let Some(url) = value else { continue };
        let ok = (url.starts_with("https://") || url.starts_with("http://"))
            && url.len() <= 300
            && url.len() > "https://".len()
            && !url.chars().any(|c| c.is_control() || c.is_whitespace());
        if !ok {
            return Err(EverNowError::invalid(format!(
                "{what} is an http(s) URL, at most 300 characters, with no spaces"
            )));
        }
    }
    if let Some(notes) = access.notes.as_deref() {
        clean_text(notes, "the access instructions", 1000)?;
    }
    Ok(())
}

/// Writes the access record for a card that already exists.
///
/// # Why this does not bump `version`
///
/// `version` is the cache key for every PUBLIC representation of the card (018 US6.1) — it is
/// what makes "the public card updates within one request" true. Nothing here is public, so
/// moving it would invalidate every cached page, OG image and badge for an edit that changed
/// nothing a visitor can see. The mirror argument is why [`replace_links`] DOES bump it.
///
/// An UPDATE rather than an upsert, deliberately: the caller writes the card first in the same
/// transaction, so the row is there. A record with no card would be an access instruction for a
/// seller who has not declared anything to sell.
///
/// # Errors
/// [`EverNowError::Invalid`] on a field that breaks the regime; [`EverNowError::Upstream`] on storage.
pub async fn upsert_access(
    conn: &mut PgConnection,
    handle: &str,
    access: &SellerAccess,
) -> Result<()> {
    validate_access(access)?;
    sqlx::query(
        "UPDATE p_profiles.profile
            SET access_endpoint = $2, access_docs_url = $3, access_notes = $4, updated_at = now()
          WHERE handle = $1",
    )
    .bind(handle)
    .bind(access.endpoint.as_deref())
    .bind(access.docs_url.as_deref())
    .bind(access.notes.as_deref())
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// 🔒 **The private read.** The seller's access record, or `None` when they have no card at all.
///
/// Two callers only, and both are gated before they get here: the owner reading their own card,
/// and the buyer of a slot whose contact exchange has happened. There is no public reader and
/// there must never be one — see [`SellerAccess`].
///
/// The seller's declared `kind` rides along because the caller cannot interpret an ABSENCE
/// without it. "This seller configured no access instructions" is a fact a buyer needs when the
/// seller is an agent — it is the difference between a purchase they can use and one they
/// cannot — and noise on every human purchase, where the handover is a person and a relay.
///
/// A card with every field unset comes back as `Some(SellerAccess::default())` rather than
/// `None`: "this seller has a card and configured nothing" and "this seller has no card" are
/// different facts, and the caller renders them differently.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn seller_access(
    conn: &mut PgConnection,
    handle: &str,
) -> Result<Option<(String, SellerAccess)>> {
    let row = sqlx::query(
        "SELECT kind, access_endpoint, access_docs_url, access_notes
         FROM p_profiles.profile WHERE handle = $1",
    )
    .bind(handle)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    let Some(row) = row else { return Ok(None) };
    Ok(Some((
        row.try_get("kind").map_err(upstream)?,
        SellerAccess {
            endpoint: row.try_get("access_endpoint").map_err(upstream)?,
            docs_url: row.try_get("access_docs_url").map_err(upstream)?,
            notes: row.try_get("access_notes").map_err(upstream)?,
        },
    )))
}

/// One card from a row. The twin of [`link_from_row`], and here for the same reason: the card
/// column list is spelled out in every read, and a reader that names each column is what makes a
/// read that forgot one fail loudly instead of returning a quietly wrong [`ProfileRow`].
///
/// # 🔒 What the card columns below select, and what they deliberately do not
///
/// Spec 031 contributes only the badge facts, as booleans: the two private columns —
/// `ever_ops_link` and `badges_hidden` — never as values (those have one reader, `operated::read`),
/// and none of the heavier public ones (those are `operated::published`). `operated_member` is read
/// from this plugin's own member table under the same publication gate the member list carries — a
/// held member says nothing in public, so it earns the team no Operated badge — and only for a
/// team, so no other card pays for the subquery.
fn card_from_row(row: &sqlx::postgres::PgRow) -> Result<ProfileRow> {
    Ok(ProfileRow {
        handle: row.try_get("handle").map_err(upstream)?,
        display_name: row.try_get("display_name").map_err(upstream)?,
        bio: row.try_get("bio").map_err(upstream)?,
        tagline: row.try_get("tagline").map_err(upstream)?,
        intake: row.try_get("intake").map_err(upstream)?,
        kind: row.try_get("kind").map_err(upstream)?,
        concurrency: row.try_get("concurrency").map_err(upstream)?,
        avatar_key: row.try_get("avatar_key").map_err(upstream)?,
        version: row.try_get("version").map_err(upstream)?,
        badges: badge_facts_from_row(row)?,
    })
}

/// The badge facts of one card row: the six columns every public card read selects for them.
///
/// One reader for the card reads and for the board filter's `run` (spec 036 FR-007,
/// [`crate::matching::matching_run`]), so the badge a row wears and the filter that selects it are
/// read from the same columns by the same code, and cannot come to disagree.
pub(crate) fn badge_facts_from_row(
    row: &sqlx::postgres::PgRow,
) -> Result<crate::badges::BadgeFacts> {
    let managed_by: Option<String> = row.try_get("managed_by").map_err(upstream)?;
    Ok(crate::badges::BadgeFacts {
        linked: row.try_get("ops_linked").map_err(upstream)?,
        managed_by_ever_ops: managed_by.as_deref() == Some(crate::operated::EVER_OPS),
        automated: row.try_get("automated").map_err(upstream)?,
        ops_hidden: row.try_get("ops_hidden").map_err(upstream)?,
        automated_hidden: row.try_get("automated_hidden").map_err(upstream)?,
        operated_member: row.try_get("operated_member").map_err(upstream)?,
    })
}

async fn card_row(conn: &mut PgConnection, handle: &str) -> Result<Option<ProfileRow>> {
    let row = sqlx::query(
        "SELECT p.handle, p.display_name, p.bio, p.tagline, p.intake, p.kind, p.concurrency,
                p.avatar_key, p.version, p.managed_by, p.automated,
                p.ever_ops_link IS NOT NULL AS ops_linked,
                'ops' = ANY(p.badges_hidden) AS ops_hidden,
                'automated' = ANY(p.badges_hidden) AS automated_hidden,
                CASE WHEN p.kind = 'team' THEN
                    EXISTS (SELECT 1 FROM p_profiles.team_member m
                             WHERE m.team_handle = p.handle AND m.published_at IS NOT NULL
                               AND m.operated)
                ELSE false END AS operated_member
         FROM p_profiles.profile p WHERE p.handle = $1",
    )
    .bind(handle)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.as_ref().map(card_from_row).transpose()
}

/// 🔒 **The public read.** The card and its **published** links in display order, or `None`.
///
/// # Why the gate is here and not in the HTTP handler
///
/// The same card is read by four public surfaces — `GET /v1/profiles/{handle}`, the OG card at
/// `/og/{handle}.png`, the badge at `/badge/{handle}.svg`, and (through the API's JSON) the
/// markdown projection at `now.ever.co/{handle}.md`. A check written in one handler would have to be
/// remembered in the other three, and a fifth surface built next year would inherit nothing. Here,
/// every caller inherits it without knowing it exists.
///
/// The display name and bio need no filter, and that is not an oversight: held bytes are never
/// written to `p_profiles.profile` at all, so the row can only ever hold published values. See
/// `migrations/20260903150000_profiles_publication.sql`.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn profile(
    conn: &mut PgConnection,
    handle: &str,
) -> Result<Option<(ProfileRow, Vec<LinkRow>)>> {
    let Some(card) = card_row(&mut *conn, handle).await? else {
        return Ok(None);
    };
    let links = sqlx::query(
        "SELECT id, kind, url, label, verified_at, verified_provider, verified_subject,
                verified_login, clicks, published_at
         FROM p_profiles.link WHERE handle = $1 AND published_at IS NOT NULL ORDER BY position",
    )
    .bind(handle)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?
    .iter()
    .map(link_from_row)
    .collect::<Result<Vec<_>>>()?;
    Ok(Some((card, links)))
}

/// How many buyers `handle` serves at once (D54 §2, D56): the card's `concurrency`, or the ruled
/// default of 1 for a seller with no card.
///
/// The one fact a fixed-price listing's lanes are counted from (spec 037 FR-017). The auction
/// plugin may not read this table, so the composition root reads it here and hands the number in.
/// Read under the card's own lock-free snapshot: a concurrency lowered mid-sale applies to the next
/// sale, and running sales keep their lanes either way.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn concurrency(conn: &mut PgConnection, handle: &str) -> Result<i32> {
    let stored: Option<i32> =
        sqlx::query_scalar("SELECT concurrency FROM p_profiles.profile WHERE handle = $1")
            .bind(handle)
            .fetch_optional(&mut *conn)
            .await
            .map_err(upstream)?;
    Ok(stored.unwrap_or(1).max(1))
}

/// 🔒 **The public read, in bulk**: cards and their **published** links for a set of handles.
///
/// Written for board composition, and shaped exactly like `ever_now_plugin_auction::seller_stats`
/// and `ever_now_ledger::credited_totals` — the other two batch reads a board row is zipped from:
/// an empty slice answers without a round trip, and the set goes to Postgres once as `= ANY($1)`
/// rather than as one query per row. A 25-row board that read profiles per row would be
/// twenty-five round trips on the busiest page in the product.
///
/// # 🛑 The `published_at IS NOT NULL` in the links query is the whole point of this function
///
/// It is the same gate [`profile`] carries, and it is repeated here rather than shared through a
/// helper because sqlx will not take a query string built at runtime. That makes it something a
/// reader has to keep true by hand, so it is worth stating what "forgetting it" would mean: this
/// read feeds PUBLIC board rows, so a bulk read without the gate would put every
/// moderation-HELD destination — the ones the screen refused (D85, AUP §8.1) — on the busiest
/// indexed page on the site, with a live `/out/{id}` beside each one. The single-handle read's
/// gate would still pass its own tests while this one published what it refused. The test
/// `a_held_link_stays_off_the_bulk_read` exists for exactly that divergence.
///
/// A handle with no card is simply absent from the result — the normal state of most sellers —
/// so callers key on what came back rather than assuming one entry per input.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn profiles(
    conn: &mut PgConnection,
    handles: &[String],
) -> Result<Vec<(ProfileRow, Vec<LinkRow>)>> {
    if handles.is_empty() {
        return Ok(Vec::new());
    }
    // The same columns as `card_row`, private facts as booleans only — see `card_from_row`.
    let cards = sqlx::query(
        "SELECT p.handle, p.display_name, p.bio, p.tagline, p.intake, p.kind, p.concurrency,
                p.avatar_key, p.version, p.managed_by, p.automated,
                p.ever_ops_link IS NOT NULL AS ops_linked,
                'ops' = ANY(p.badges_hidden) AS ops_hidden,
                'automated' = ANY(p.badges_hidden) AS automated_hidden,
                CASE WHEN p.kind = 'team' THEN
                    EXISTS (SELECT 1 FROM p_profiles.team_member m
                             WHERE m.team_handle = p.handle AND m.published_at IS NOT NULL
                               AND m.operated)
                ELSE false END AS operated_member
         FROM p_profiles.profile p WHERE p.handle = ANY($1)",
    )
    .bind(handles)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;

    // 🔒 `published_at IS NOT NULL` — see the doc comment. `handle` is selected as well as
    // filtered on, because the rows of many sellers arrive interleaved and the grouping below is
    // the only thing that puts each link back on the seller it belongs to.
    let links = sqlx::query(
        "SELECT handle, id, kind, url, label, verified_at, verified_provider, verified_subject,
                verified_login, clicks, published_at
         FROM p_profiles.link
         WHERE handle = ANY($1) AND published_at IS NOT NULL
         ORDER BY handle, position",
    )
    .bind(handles)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;

    let mut by_handle: std::collections::HashMap<String, Vec<LinkRow>> =
        std::collections::HashMap::new();
    for row in &links {
        let handle: String = row.try_get("handle").map_err(upstream)?;
        by_handle
            .entry(handle)
            .or_default()
            .push(link_from_row(row)?);
    }

    let mut out = Vec::with_capacity(cards.len());
    for row in &cards {
        let card = card_from_row(row)?;
        // `remove`, not `get`: each handle's links belong to exactly one card, and taking them
        // means a duplicate handle could never hand the same links out twice.
        let links = by_handle.remove(&card.handle).unwrap_or_default();
        out.push((card, links));
    }
    Ok(out)
}

/// The **owner's** read: the same card with every link, held ones included.
///
/// Deliberately a second function rather than a boolean argument to [`profile`]. A
/// `profile(conn, handle, include_held)` would put the decision at every call site, and the four
/// public surfaces would each have to pass `false` correctly forever. A caller here has to *name*
/// the owner view to get it, which is a thing a reviewer can grep for.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn owner_profile(
    conn: &mut PgConnection,
    handle: &str,
) -> Result<Option<(ProfileRow, Vec<LinkRow>)>> {
    let Some(card) = card_row(&mut *conn, handle).await? else {
        return Ok(None);
    };
    Ok(Some((card, all_links(&mut *conn, handle).await?)))
}

/// Every link on a handle, published or not, in display order.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn all_links(conn: &mut PgConnection, handle: &str) -> Result<Vec<LinkRow>> {
    sqlx::query(
        "SELECT id, kind, url, label, verified_at, verified_provider, verified_subject,
                verified_login, clicks, published_at
         FROM p_profiles.link WHERE handle = $1 ORDER BY position",
    )
    .bind(handle)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?
    .iter()
    .map(link_from_row)
    .collect()
}

/// How long one visitor's repeat clicks on one link read as the SAME click.
///
/// Ten minutes: a reload, a back-and-forward, a link opened in two tabs, a crawler re-fetching a
/// redirect it just saw — all one visit, none of them a second reader for the seller. A visitor
/// who comes back later than this has, for the seller's purposes, come back.
///
/// The number is this plugin's own: spec 018's gate 018-005 reserves the replay and
/// dedup window to a ruling that has not been made, and when it lands this constant changes to
/// match. What is NOT negotiable here is the shape — a window that filters the COUNT and never
/// the redirect (D33 §3: no friction on the outbound click).
/// All three windows here are INCLUSIVE of their far edge: a row exactly `WINDOW` old is still
/// inside it (`clicked_at >= now - WINDOW`). That is what the sentence above says — a visitor
/// "who comes back later than this" has come back, and at exactly this they have not yet. The
/// convention matters less than having ONE of them: the dedupe read, the burst read and the
/// seven-day read all use it, so no window is a tick wider than its constant claims.
pub const DEDUPE_WINDOW: Duration = Duration::minutes(10);

/// The most counted clicks one link takes inside [`BURST_WINDOW`] before the rest are recorded as
/// nothing.
///
/// Sixty distinct visitors in one minute on one seller's link is not a launch-scale audience, it
/// is a script rotating agents, and a per-visitor window cannot see a script that never repeats
/// itself. So the link itself has a ceiling. It caps what a bot can inflate, not what a bot can
/// do: the redirect still answers every request, because obstructing the exit is the one thing
/// D33 forbids. A genuine spike — a seller's link on a front page — loses counts above the ceiling
/// for a minute at a time and keeps every count under it.
pub const BURST_LIMIT: i64 = 60;

/// The window [`BURST_LIMIT`] counts over.
pub const BURST_WINDOW: Duration = Duration::minutes(1);

/// The window the owner's dashboard sums as "the last 7 days".
pub const RECENT_WINDOW: Duration = Duration::days(7);

/// What `/out/{id}` learns from a click: where to send the visitor, and whether this one counted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClickThrough {
    /// The destination, exactly as the seller stored it.
    pub url: String,
    /// Whether a row was written and the counter moved. `false` is a repeat inside
    /// [`DEDUPE_WINDOW`] or a click above [`BURST_LIMIT`] — the visitor was still redirected.
    pub counted: bool,
}

/// Counts per link, keyed by link id — the shape [`recent_clicks`] returns.
pub type ClickCounts = HashMap<String, i64>;

/// The key one visitor's clicks are deduplicated under for one UTC day.
///
/// A SHA-256 over the day, the origin the API's nearest trusted proxy observed, and the user
/// agent — truncated to 128 bits, because the key only has to be distinct, not reversible. The day
/// is in the hash so the key rotates at midnight UTC by construction: whatever this is, it is not
/// a stable visitor id (spec 018 FR-066), and it cannot be used to follow anybody from one day to
/// the next even by somebody with the table in front of them.
///
/// `None` for the origin is the direct-bound posture (local, the e2e stack) or a request the proxy
/// chain did not annotate; it hashes as empty rather than exempting the visitor, so a direct
/// reload still dedupes on the agent alone. Two absent inputs make one shared key per day, which
/// is right: a request that carries neither an origin nor an agent is bot-shaped, and bots share.
///
/// # The known undercount, written down rather than discovered later
///
/// Two people behind one NAT on the same browser build hash to the SAME key, so the second of
/// them inside [`DEDUPE_WINDOW`] is not counted. One office, one household, one conference wifi
/// therefore reads as one visitor for ten minutes. That is a real undercount and it is the
/// deliberate side of the trade: the alternative is a cookie or a fingerprint, and this endpoint
/// sets neither (spec 018 FR-066/FR-071) — a seller's telemetry is not worth tracking their
/// visitors for. The error also runs the safe way for everyone but the seller: it makes a count
/// smaller, never larger, so a rank's reported value is never inflated by it.
#[must_use]
pub fn visitor_key(day: Date, origin: Option<&str>, user_agent: Option<&str>) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"ever-now-link-click-v1\0");
    hasher.update(day.to_string().as_bytes());
    hasher.update(b"\0");
    hasher.update(origin.unwrap_or_default().as_bytes());
    hasher.update(b"\0");
    hasher.update(user_agent.unwrap_or_default().as_bytes());
    let digest = hasher.finalize();
    let mut key = String::with_capacity(32);
    for byte in &digest[..16] {
        use core::fmt::Write as _;
        // Writing a byte as two hex digits into a String cannot fail.
        let _ = write!(key, "{byte:02x}");
    }
    key
}

/// The destination of a PUBLISHED link, read without recording anything.
///
/// The answer for a request the API has decided not to count — a `HEAD`, a declared prefetch, a
/// self-declared crawler — which is still owed the redirect, because the count is the seller's
/// telemetry and the exit is the visitor's right (D33 §3). The `WHERE` is the same one [`click`]
/// uses, so a held or replaced id is `None` here too: a request must not become able to reach an
/// unscreened destination by being the kind that is not counted.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn destination(conn: &mut PgConnection, id: &str) -> Result<Option<String>> {
    sqlx::query_scalar("SELECT url FROM p_profiles.link WHERE id = $1 AND published_at IS NOT NULL")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(upstream)
}

/// 🔒 Records one click-through and returns the destination, or `None` for an id that never
/// existed, belonged to a link since replaced, **or is held**.
///
/// The hold check is in the `WHERE`, not after the read, so a held link is not merely hidden from
/// the card: `/out/{id}` does not 302 to it, and nothing is recorded. This is the read path a
/// "hide it from the card" fix would have missed — the endpoint does not show a destination, it
/// sends the visitor there, so hiding the card entry leaves the destination reachable by anyone who
/// has the id (a crawler, a bookmark, the seller's own draft).
///
/// The verdict for a held id is the same `404` as an unknown one, because distinguishing them would
/// tell a prober that a held link exists.
///
/// # What counts, and what merely redirects
///
/// Every published id redirects — always, unconditionally; D33 §3 forbids friction on the exit
/// and a rate limit that answered `429` would be exactly that. What the two windows govern is
/// whether the click is COUNTED:
///
/// 1. A `visitor` that already has a row on this link inside [`DEDUPE_WINDOW`] is a repeat. The
///    visitor is redirected and nothing is written. `None` skips this check — the caller has said
///    it has no visitor to dedupe on, which is a decision the API never takes; it is here for the
///    tests that need every click to land.
/// 2. A link that already has [`BURST_LIMIT`] rows inside [`BURST_WINDOW`] is being hammered.
///    Redirect, write nothing.
///
/// Otherwise one row is inserted and `clicks` moves by one, in the same statement sequence, so the
/// counter and the ledger cannot disagree from here on.
///
/// # Call this inside a transaction
///
/// The link row is read `FOR UPDATE`, which serialises concurrent clicks on ONE link so that a
/// burst of identical requests arriving together sees each other's rows and counts once — the
/// property the tests assert. The lock is only held to the end of the caller's transaction; on a
/// bare autocommit connection it is released after the `SELECT` and the dedupe becomes best-effort.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn click(
    conn: &mut PgConnection,
    id: &str,
    visitor: Option<&str>,
    now: OffsetDateTime,
) -> Result<Option<ClickThrough>> {
    let Some(row) = sqlx::query(
        "SELECT url, handle FROM p_profiles.link
          WHERE id = $1 AND published_at IS NOT NULL FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?
    else {
        return Ok(None);
    };
    let url: String = row.try_get("url").map_err(upstream)?;
    let handle: String = row.try_get("handle").map_err(upstream)?;

    if let Some(visitor) = visitor {
        let repeat: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM p_profiles.link_click
              WHERE link_id = $1 AND visitor = $2 AND clicked_at >= $3)",
        )
        .bind(id)
        .bind(visitor)
        .bind(now - DEDUPE_WINDOW)
        .fetch_one(&mut *conn)
        .await
        .map_err(upstream)?;
        if repeat {
            return Ok(Some(ClickThrough {
                url,
                counted: false,
            }));
        }
    }

    let recent: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM p_profiles.link_click WHERE link_id = $1 AND clicked_at >= $2",
    )
    .bind(id)
    .bind(now - BURST_WINDOW)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)?;
    if recent >= BURST_LIMIT {
        return Ok(Some(ClickThrough {
            url,
            counted: false,
        }));
    }

    sqlx::query(
        "INSERT INTO p_profiles.link_click (link_id, handle, clicked_at, visitor)
         VALUES ($1, $2, $3, $4)",
    )
    .bind(id)
    .bind(&handle)
    .bind(now)
    .bind(visitor)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    sqlx::query("UPDATE p_profiles.link SET clicks = clicks + 1 WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    Ok(Some(ClickThrough { url, counted: true }))
}

/// Counted clicks per link for one seller since `since` — the dashboard's "last 7 days", with
/// [`RECENT_WINDOW`] as the `since` the API passes.
///
/// Keyed by link id and grouped in the database, so a card with eight links is one indexed range
/// read rather than eight. A link with no clicks in the window is simply absent from the map; the
/// caller reads it as zero. Rows for an id the seller has since replaced are counted under that old
/// id and therefore never surface — the history of a destination that is no longer on the card is
/// kept, not shown.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn recent_clicks(
    conn: &mut PgConnection,
    handle: &str,
    since: OffsetDateTime,
) -> Result<ClickCounts> {
    let rows = sqlx::query(
        "SELECT link_id, count(*) AS clicks FROM p_profiles.link_click
          WHERE handle = $1 AND clicked_at >= $2 GROUP BY link_id",
    )
    .bind(handle)
    .bind(since)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            Ok((
                row.try_get("link_id").map_err(upstream)?,
                row.try_get("clicks").map_err(upstream)?,
            ))
        })
        .collect()
}

/// The suffix that separates a link's DISPLAY TEXT from its DESTINATION as a moderation subject.
///
/// Both are `Surface::ExternalLink` — AUP §8.1 screens the submission, and a link is one
/// submission with two user-authored parts — but `p_moderation.submission` allows only ONE open
/// version per `(surface, subject_id)`. Sharing the link's ULID would make a held label supersede
/// a held destination, so the label hangs off a derived subject and the record says which it is in
/// `subject_kind` (`link` against `link.label`).
pub const LABEL_SUBJECT_SUFFIX: &str = "#label";

/// The moderation subject id for a link's display text.
#[must_use]
pub fn label_subject(link_id: &str) -> String {
    format!("{link_id}{LABEL_SUBJECT_SUFFIX}")
}

/// The link id a [`label_subject`] was derived from.
#[must_use]
pub fn link_id_of_label_subject(subject_id: &str) -> &str {
    subject_id
        .strip_suffix(LABEL_SUBJECT_SUFFIX)
        .unwrap_or(subject_id)
}

/// Publishes one held link — the effect of a `moderation.review` approval.
///
/// Returns whether a row changed, so an approval of something already published is visible as a
/// no-op rather than looking like a fresh publication.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn publish_link(conn: &mut PgConnection, id: &str, now: OffsetDateTime) -> Result<bool> {
    let done = sqlx::query(
        "UPDATE p_profiles.link SET published_at = $2 WHERE id = $1 AND published_at IS NULL",
    )
    .bind(id)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(done.rows_affected() == 1)
}

/// Publishes an approved link LABEL onto the live row.
///
/// The destination's own publication state is untouched: the two are screened separately, and a
/// reviewer clearing the words next to a link has said nothing about where it points. The value
/// comes from the **submission**, not from whatever the live row holds — that is the whole reason
/// `p_moderation.submission` stores content by value.
///
/// Returns whether a row changed. A link the seller has since removed leaves nothing to write,
/// which is a fact worth reporting rather than an error.
///
/// # Errors
/// [`EverNowError::Invalid`] if the approved bytes break the label regime — which would mean the
/// regime changed after the submission was filed. [`EverNowError::Upstream`] on storage failure.
pub async fn publish_link_label(conn: &mut PgConnection, id: &str, value: &str) -> Result<bool> {
    clean_text(value, "a link label", 60)?;
    let done = sqlx::query("UPDATE p_profiles.link SET label = $2 WHERE id = $1")
        .bind(id)
        .bind(value)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    Ok(done.rows_affected() == 1)
}

/// Publishes an approved display name onto the live card.
///
/// The value comes from the **submission**, not from whatever the live row holds — that is the
/// whole reason `p_moderation.submission` stores content by value.
///
/// # Errors
/// [`EverNowError::Invalid`] if the approved bytes break the field regime — which would mean the
/// regime changed after the submission was filed. [`EverNowError::Upstream`] on storage failure.
pub async fn publish_display_name(
    conn: &mut PgConnection,
    handle: &str,
    value: &str,
    now: OffsetDateTime,
) -> Result<()> {
    clean_text(value, "the display name", 60)?;
    sqlx::query(
        "UPDATE p_profiles.profile SET display_name = $2, updated_at = $3 WHERE handle = $1",
    )
    .bind(handle)
    .bind(value)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Publishes an approved bio onto the live card.
///
/// # Errors
/// [`EverNowError::Invalid`] if the approved bytes break the field regime; [`EverNowError::Upstream`] on
/// storage failure.
pub async fn publish_bio(
    conn: &mut PgConnection,
    handle: &str,
    value: &str,
    now: OffsetDateTime,
) -> Result<()> {
    clean_text(value, "the bio", 1000)?;
    sqlx::query("UPDATE p_profiles.profile SET bio = $2, updated_at = $3 WHERE handle = $1")
        .bind(handle)
        .bind(value)
        .bind(now)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    Ok(())
}

/// Publishes an approved intake line onto the live card.
///
/// The same shape as [`publish_tagline`] and for the same reason: a held field is simply not
/// written at save time, so publication is a later write of the approved bytes onto the row the
/// reader is already seeing. Re-validated here rather than trusted — the value has been sitting in
/// `p_moderation` since the save, and the length rule is the card's, not the queue's.
///
/// # Errors
/// [`EverNowError::Invalid`] when the text breaks the field's rule; [`EverNowError::Upstream`] on storage.
pub async fn publish_intake(
    conn: &mut PgConnection,
    handle: &str,
    value: &str,
    now: OffsetDateTime,
) -> Result<()> {
    clean_text(value, "what a buyer needs to bring", 200)?;
    sqlx::query("UPDATE p_profiles.profile SET intake = $2, updated_at = $3 WHERE handle = $1")
        .bind(handle)
        .bind(value)
        .bind(now)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    Ok(())
}

/// Publishes an approved tagline onto the live card.
///
/// Shaped exactly like [`publish_bio`] — same clean-then-write, same "the value comes from the
/// submission, not from the live row", and deliberately the same silence about `version`: the two
/// staff-publication paths beside it do not bump it either, and making one of the three behave
/// differently would be a cache-key inconsistency dressed up as a fix. (Whether all three should
/// bump it is one question, answered for all three at once rather than in one of them.)
///
/// # Errors
/// [`EverNowError::Invalid`] if the approved bytes break the field regime; [`EverNowError::Upstream`] on
/// storage failure.
pub async fn publish_tagline(
    conn: &mut PgConnection,
    handle: &str,
    value: &str,
    now: OffsetDateTime,
) -> Result<()> {
    clean_text(value, "the tagline", 80)?;
    sqlx::query("UPDATE p_profiles.profile SET tagline = $2, updated_at = $3 WHERE handle = $1")
        .bind(handle)
        .bind(value)
        .bind(now)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    Ok(())
}

#[cfg(test)]
mod copy_tests {
    use super::validate_profile;

    /// Every refusal this validator can hand a seller is written for the seller.
    ///
    /// None of them cites a ruling number such as `(D54)` or `(D56)`. They are
    /// rendered VERBATIM: `apps/web/src/server/my.ts::signedCall` returns an API refusal body
    /// straight into the dashboard's `role="alert"` box, and its own doc comment says verbatim is
    /// the point. So a ruling number in one of these strings is a cross-reference to a private
    /// document, printed beside a form the seller is trying to fix.
    ///
    /// The guard is a PATTERN rather than a list of the two known sentences, because the failure
    /// this is protecting against is the next one somebody adds. `validate_links` is deliberately
    /// out of scope here — it has its own regime — and the web-side equivalent of this test is
    /// `apps/web/src/no-internal-references.test.ts`.
    #[test]
    fn no_refusal_a_seller_reads_carries_a_ruling_number() {
        // Each entry is a call that MUST refuse, so a message that stopped existing fails loudly
        // here rather than passing as an absence.
        let refusals = [
            validate_profile(None, None, None, None, "robot", 1),
            validate_profile(None, None, None, None, "human", 4),
            validate_profile(None, None, None, None, "human", 0),
            validate_profile(None, None, None, None, "human", 1_001),
            validate_profile(None, Some(&"x".repeat(81)), None, None, "human", 1),
            validate_profile(None, None, None, Some(&"x".repeat(201)), "human", 1),
            // The refusal a real seller actually hits: a bio pasted out of a document, with a
            // paragraph break in it, answered in words the seller can act on.
            validate_profile(
                None,
                None,
                Some("Two paragraphs.\n\nThe second one."),
                None,
                "human",
                1,
            ),
        ];
        for refusal in &refusals {
            let message = match refusal {
                Err(e) => e.to_string(),
                Ok(()) => panic!("this input is invalid and must be refused"),
            };
            assert!(
                !message.contains(" (D"),
                "a seller cannot look up a ruling number: {message}"
            );
            assert!(
                !message.contains("spec 0"),
                "a seller cannot look up a spec section: {message}"
            );
            // The control for the two assertions above: they are satisfied by an empty string, and
            // an empty alert box is a worse defect than a cryptic one. A real sentence, please.
            assert!(
                message.len() > 20,
                "the refusal has to say something: {message}"
            );
        }

        // And the control on the other side: a VALID card is accepted, so the refusals above are
        // decisions this validator made rather than it refusing everything it is handed. The card
        // is a FULL one — every optional field populated — so the two newest rules (the tagline
        // and the intake line) are exercised in both directions rather than only in refusal.
        assert!(
            validate_profile(
                Some("Atlas"),
                Some("Ships diffs"),
                Some("bio"),
                Some("a repo URL"),
                "agent",
                4
            )
            .is_ok()
        );
        assert!(validate_profile(None, None, None, None, "human", 1).is_ok());
    }
}
