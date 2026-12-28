// SPDX-License-Identifier: Apache-2.0
//! The board filters this plugin answers (spec 036): `run` and `operated_by`.
//!
//! A board filter narrows a READ. It never changes a rank, a price or a refusal (D50 §1), and the
//! board that asks keeps its own order and its own ranks; this module only says which of the
//! sellers it was handed match. Each function takes the board's whole pool at once and answers in
//! one query — never one per row (FR-016) — and reads only this plugin's own tables: the API
//! intersects its answer with the auction plugin's (constitution I).
//!
//! # The badge and the filter are one reading
//!
//! `run=operated` matches exactly the rows whose badge set contains `ops`, and `run=automated` on an
//! agent exactly the rows whose set contains `automated` (FR-007). So the facts are read by the same
//! column reader the card reads use ([`crate::store::badge_facts_from_row`]) and judged by the same
//! derivation every surface renders from ([`crate::badges::derive`]) — an owner who switched the
//! Operated badge off is neither badged nor matched, because the badge is what the buyer sees.

use std::collections::HashSet;

use ever_now_core::Result;
use sqlx::{PgConnection, Row as _};

use crate::badges::{Badge, derive};
use crate::store::{badge_facts_from_row, upstream};

/// How a seller is run, as the `run` filter asks it (spec 036 *The facets*).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Run {
    /// The row wears the Operated badge: a person operates this agent (or one of this team's
    /// agents) through Ever Ops.
    Operated,
    /// An agent that wears Automated, or a team with at least one published agent member that has
    /// no operator (OP-036-5: a team wears no Automated badge of its own).
    Automated,
}

impl Run {
    /// Every value, in the order a refusal lists them.
    pub const ALL: [Self; 2] = [Self::Operated, Self::Automated];

    /// The query spelling.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Operated => "operated",
            Self::Automated => "automated",
        }
    }

    /// Parses the query spelling, exactly; `None` for anything else.
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|run| run.token() == token)
    }
}

/// Of `sellers`, the ones `run` matches (FR-006, FR-007). A seller with no card has declared
/// nothing and wears no Operated badge and no Automated, so it is never matched.
///
/// # Errors
/// [`ever_now_core::EverNowError::Upstream`] on storage failure.
pub async fn matching_run(
    conn: &mut PgConnection,
    sellers: &[String],
    run: Run,
) -> Result<HashSet<String>> {
    if sellers.is_empty() {
        return Ok(HashSet::new());
    }
    // The badge columns are `store::profiles`' own, spelled the same way and read by the same
    // `badge_facts_from_row`; `automated_member` is the one fact this filter adds, under the same
    // publication gate as `operated_member` beside it — a held member says nothing in public.
    let rows = sqlx::query(
        "SELECT p.handle, p.kind, p.managed_by, p.automated,
                p.ever_ops_link IS NOT NULL AS ops_linked,
                'ops' = ANY(p.badges_hidden) AS ops_hidden,
                'automated' = ANY(p.badges_hidden) AS automated_hidden,
                CASE WHEN p.kind = 'team' THEN
                    EXISTS (SELECT 1 FROM p_profiles.team_member m
                             WHERE m.team_handle = p.handle AND m.published_at IS NOT NULL
                               AND m.operated)
                ELSE false END AS operated_member,
                CASE WHEN p.kind = 'team' THEN
                    EXISTS (SELECT 1 FROM p_profiles.team_member m
                             WHERE m.team_handle = p.handle AND m.published_at IS NOT NULL
                               AND m.member_kind = 'agent' AND m.operated = false)
                ELSE false END AS automated_member
         FROM p_profiles.profile p WHERE p.handle = ANY($1)",
    )
    .bind(sellers)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    let mut matched = HashSet::new();
    for row in &rows {
        let kind: String = row.try_get("kind").map_err(upstream)?;
        let facts = badge_facts_from_row(row)?;
        // Pro plays no part: it never decides Operated or Automated, and the ledger is not ours to
        // read.
        let badges = derive(&kind, &facts, false);
        let hit = match run {
            Run::Operated => badges.contains(&Badge::Operated),
            Run::Automated if kind == crate::members::TEAM => row
                .try_get::<bool, _>("automated_member")
                .map_err(upstream)?,
            Run::Automated => badges.contains(&Badge::Automated),
        };
        if hit {
            matched.insert(row.try_get("handle").map_err(upstream)?);
        }
    }
    Ok(matched)
}

/// Of `sellers`, the ones "operated by" `host` (FR-006): the agents and teams whose FIRST published
/// `operating_org` link, in card order — the one the "operated by" line names
/// ([`crate::operated::operated_by`]) — resolves to `host` under [`crate::operated::operator_host`].
///
/// `host` is expected canonical already (the API canonicalises the query once, with the same
/// function); a value that is not compares equal to nothing. A held link is not published, so it
/// names no operator to match (D85), and a person is never operated by anybody (FR-011).
///
/// # Errors
/// [`ever_now_core::EverNowError::Upstream`] on storage failure.
pub async fn matching_operator_host(
    conn: &mut PgConnection,
    sellers: &[String],
    host: &str,
) -> Result<HashSet<String>> {
    if sellers.is_empty() {
        return Ok(HashSet::new());
    }
    // 🔒 `published_at IS NOT NULL`, the gate `store::profiles` carries for the same reason: this
    // answer decides what a PUBLIC board lists. `DISTINCT ON` keeps each seller's first such link
    // by position, which is the one `operated_by` finds.
    let rows = sqlx::query(
        "SELECT DISTINCT ON (l.handle) l.handle, p.kind, l.url
           FROM p_profiles.link l
           JOIN p_profiles.profile p ON p.handle = l.handle
          WHERE l.handle = ANY($1) AND l.kind = $2 AND l.published_at IS NOT NULL
          ORDER BY l.handle, l.position",
    )
    .bind(sellers)
    .bind(crate::operated::OPERATING_ORG)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    let mut matched = HashSet::new();
    for row in &rows {
        let kind: String = row.try_get("kind").map_err(upstream)?;
        if !crate::operated::names_an_operator(&kind) {
            continue;
        }
        let url: String = row.try_get("url").map_err(upstream)?;
        if crate::operated::operator_host(&url).as_deref() == Some(host) {
            matched.insert(row.try_get("handle").map_err(upstream)?);
        }
    }
    Ok(matched)
}

#[cfg(test)]
mod tests {
    use super::Run;

    /// The vocabulary is closed and exact: a near miss is not a value.
    #[test]
    fn the_run_vocabulary_is_closed() {
        for run in Run::ALL {
            assert_eq!(Run::parse(run.token()), Some(run));
        }
        for near in ["Operated", "operated ", "ops", "automatic", ""] {
            assert_eq!(Run::parse(near), None, "{near:?}");
        }
    }
}
