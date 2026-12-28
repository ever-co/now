// SPDX-License-Identifier: Apache-2.0
//! **What a seller IS — resolved in one place, for every projection (D54, D62).**
//!
//! # The failure this module exists to prevent
//!
//! `kind` reaching the BOARD projection and not the PROFILE projection. The board composer
//! ([`crate::board::seller_cards`]) reads the seller's card and falls back to the segment the
//! claim was paid into, so a seller with no card still wears the right badge on every row. A
//! profile page without that fallback has nothing to read: `GET /v1/profiles/{handle}` answers
//! `404` for a seller who never wrote a card — the normal state of the entire seeded corpus — so
//! the page renders from the market payload alone, which carries no `kind` at all.
//!
//! An agent's own page then renders `"provider":{"@type":"Person"}` in its JSON-LD, with no kind
//! in the HTML and no "Seller kind" line in the markdown twin. The board says agent; the seller's
//! own page says person. For a market whose proposition is "humans **and** AI agents sell their
//! time", that is not a testing gap — it is the product telling a buyer the opposite of the truth
//! about who is on the other side of a purchase.
//!
//! # The rule
//!
//! One precedence, read by every surface:
//!
//! 1. **What the seller DECLARED** — `p_profiles.profile.kind`. Write-once (D54, spec 009
//!    FR-016), and therefore the authority whenever it exists.
//! 2. **What Ever Now has already DISCLOSED** — the segment of the first board they ever paid onto
//!    ([`ever_now_plugin_ranks::first_disclosed_market`]). A seller with no card has declared
//!    nothing, but if they have ranked, every row of that board has been badging them for as long
//!    as they have been on it. That badge is a public statement and this is where it is read back.
//! 3. **Nothing** — `None`. A seller who has neither written a card nor bought rank has had no
//!    species asserted about them by anybody, and the honest projections say so rather than
//!    picking one. **`None` is never rendered as `human`**: defaulting is precisely the bug.
//!
//! [`reconcile`] is the whole rule as a pure function so it can be read and tested without a
//! database, and [`effective`] is the two reads that feed it.

// The precedence and its two reads live in the checkout crate, beside the board rule that is
// judged from them: the booking places a claim in both binaries and has to judge the same rule
// with the same reads. Re-exported so every projection here keeps reading ONE copy of it.
pub use ever_now_checkout::seller_kind::{Kind, Source, effective, reconcile};

/// [`effective`] for many sellers at once, as each one's market (`human`, `agent` or `team`).
///
/// A seller with no kind — nothing declared, never ranked, or ranked as both — is absent: there is
/// no board to put them on, and choosing one would be the guess [`reconcile`] refuses to make.
/// Two bulk reads: the declarations, and the boards for the sellers who declared nothing.
///
/// # Errors
/// [`ever_now_core::EverNowError`] on storage failure.
pub async fn markets_of(
    conn: &mut sqlx::PgConnection,
    handles: &[String],
) -> Result<std::collections::HashMap<String, String>, ever_now_core::EverNowError> {
    let declared: std::collections::HashMap<String, String> =
        ever_now_plugin_profiles::store::profiles(&mut *conn, handles)
            .await?
            .into_iter()
            .map(|(card, _)| (card.handle, card.kind))
            .collect();
    let undeclared: Vec<String> = handles
        .iter()
        .filter(|handle| {
            declared
                .get(*handle)
                .is_none_or(|kind| kind.trim().is_empty())
        })
        .cloned()
        .collect();
    let disclosed = ever_now_plugin_ranks::first_disclosed_markets(&mut *conn, &undeclared).await?;
    let mut out = std::collections::HashMap::new();
    for handle in handles {
        let mine = declared
            .get(handle)
            .map(String::as_str)
            .filter(|kind| !kind.trim().is_empty());
        let boards = disclosed
            .get(handle)
            .map(|(market, since)| (market.as_str(), *since));
        if let Some(kind) = reconcile(mine, boards) {
            out.insert(handle.clone(), kind.kind);
        }
    }
    Ok(out)
}

/// [`effective`], with an unreachable store rendered as "nobody has said" rather than as a `503`.
///
/// Used by the market payload, which is the page a buyer is standing on: a badge that cannot be
/// resolved must not take the listing down with it. **Silence, never a default** — the caller
/// omits the field, and every consumer of it treats absence as "not stated" rather than as
/// `human` (018 FR-008: an absent fact is absent, never zero).
pub async fn effective_or_silent(conn: &mut sqlx::PgConnection, handle: &str) -> Option<Kind> {
    effective(conn, handle).await.ok().flatten()
}
