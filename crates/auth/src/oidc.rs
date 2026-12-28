// SPDX-License-Identifier: Apache-2.0
//! Sign-in through an OIDC issuer (Ever ID), beside the magic link (spec 044).
//!
//! This module is the half of the flow that is about identity and storage; the HTTP half — the
//! discovery, the code exchange, the userinfo read — is `ever-now-oidc-client`, and the routes that
//! join them are the API's. Keeping the two apart is what lets the rules below be enforced inside
//! the transaction that mints the session.
//!
//! # An attempt is a bearer value like any other
//!
//! [`begin_oidc_login`] mints a `state`, a browser `binding` (each 256 bits, hex) and a PKCE
//! verifier, and stores the state and the binding only as SHA-256s — the same discipline as a
//! magic-link token. The state travels through URLs; the binding stays in the starting browser's
//! cookie. [`consume_oidc_login`] spends the attempt with one UPDATE that is also the gate: it needs
//! BOTH values, works once, for ten minutes, and only for **the provider it was minted for** — so a
//! leaked callback URL redeems nothing without the cookie, and a code from one issuer can never be
//! redeemed through another's callback.
//!
//! # Who an issuer's subject is
//!
//! [`sign_in_with_identity`] answers it in this order:
//!
//! 1. A subject this provider has signed in before is the account it was bound to — whatever
//!    address the issuer states today. An address changed at the issuer does not move the person.
//! 2. Otherwise the issuer must have **verified** the address, and the address must be **new here**:
//!    the subject then creates its account exactly the way a first magic-link sign-in does, and is
//!    bound to it. An unverified address signs nobody in.
//! 3. An address that already belongs to an account is refused, never linked. "Verified" is the
//!    issuer's word, and on a multi-tenant issuer it is only as strong as the weakest tenant: an
//!    organisation owner at ZITADEL can create a user with any address marked verified, or add an
//!    identity provider whose claims they write. Linking on that word would hand a stranger the
//!    account — and the money — of whoever owns the address here. Ever ID reaches an existing
//!    account only through a binding made when that subject created it; connecting Ever ID to an
//!    account first created by a magic link needs the person signed in through it, and is not
//!    built yet. The magic link itself stays open to every account, Ever ID-created ones included:
//!    the mailbox is its proof.

use ever_now_core::{EverNowError, Result};
use sqlx::{PgConnection, Row as _};
use time::{Duration, OffsetDateTime};

use crate::{
    Account, account_by_id, find_or_create_account, mint_token, normalise_email, plausible_email,
    token_hash, upstream,
};

/// How long a browser may take between leaving for the issuer and coming back. Long enough for a
/// second factor and a slow phone; short enough that an abandoned attempt is not a standing value.
pub const OIDC_LOGIN_TTL: Duration = Duration::minutes(10);

/// How long a spent or expired attempt is kept before the sweep removes it. A day is enough to
/// read a failed sign-in back out of the table; nothing reads it after that.
const OIDC_LOGIN_RETENTION: Duration = Duration::days(1);

/// A provider id as the schema admits it: lower-case, starts with a letter, at most 32 characters.
#[must_use]
pub fn valid_provider_id(provider: &str) -> bool {
    let mut chars = provider.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && (2..=32).contains(&provider.len())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// A freshly minted attempt: the two values the browser leg needs, each leaving the process once.
#[derive(Debug)]
pub struct OidcAttempt {
    /// The raw `state`: in the authorization URL, so it comes back on the callback URL.
    pub state: String,
    /// The raw browser binding: in the starting browser's short-lived cookie, and nowhere else.
    pub binding: String,
    /// The PKCE verifier. Only its S256 challenge leaves the server.
    pub code_verifier: String,
    /// When the attempt stops being redeemable.
    pub expires_at: OffsetDateTime,
}

/// Starts a sign-in attempt for `provider`.
///
/// Also sweeps attempts that expired more than a day ago, a bounded batch at a time, so the table
/// holds roughly one day of attempts however long the deployment runs.
///
/// # Errors
/// [`EverNowError::Invalid`] for a provider id the schema would refuse; [`EverNowError::Upstream`]
/// on storage failure.
pub async fn begin_oidc_login(
    tx: &mut PgConnection,
    provider: &str,
    now: OffsetDateTime,
) -> Result<OidcAttempt> {
    if !valid_provider_id(provider) {
        return Err(EverNowError::invalid("unknown sign-in provider"));
    }
    sqlx::query(
        "DELETE FROM oidc_login WHERE state_hash IN (
             SELECT state_hash FROM oidc_login WHERE expires_at < $1 LIMIT 500)",
    )
    .bind(now - OIDC_LOGIN_RETENTION)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;

    let state = mint_token();
    let binding = mint_token();
    // 64 hex characters: inside RFC 7636's 43–128 and entirely from its unreserved alphabet.
    let code_verifier = mint_token();
    let expires_at = now + OIDC_LOGIN_TTL;
    sqlx::query(
        "INSERT INTO oidc_login (state_hash, binding_hash, provider, code_verifier, expires_at)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(token_hash(&state))
    .bind(token_hash(&binding))
    .bind(provider)
    .bind(&code_verifier)
    .bind(expires_at)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    Ok(OidcAttempt {
        state,
        binding,
        code_verifier,
        expires_at,
    })
}

/// Spends an attempt and returns its PKCE verifier, or `None` for a state that is unknown,
/// expired, already spent, minted for a different provider, or presented without its browser's
/// binding — one answer for all five.
///
/// The consuming UPDATE is the gate, as in `verify_login`: two racing callbacks both reach it and
/// exactly one matches `consumed_at IS NULL`.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn consume_oidc_login(
    tx: &mut PgConnection,
    provider: &str,
    raw_state: &str,
    raw_binding: &str,
    now: OffsetDateTime,
) -> Result<Option<String>> {
    let row = sqlx::query(
        "UPDATE oidc_login SET consumed_at = $4
          WHERE state_hash = $1 AND binding_hash = $2 AND provider = $3
            AND consumed_at IS NULL AND expires_at > $4
          RETURNING code_verifier",
    )
    .bind(token_hash(raw_state))
    .bind(token_hash(raw_binding))
    .bind(provider)
    .bind(now)
    .fetch_optional(&mut *tx)
    .await
    .map_err(upstream)?;
    row.map(|row| row.try_get::<String, _>("code_verifier"))
        .transpose()
        .map_err(upstream)
}

/// The identity an issuer vouched for, as the sign-in binds it.
#[derive(Debug, Clone, Copy)]
pub struct ExternalIdentity<'a> {
    /// The provider id (`ever_id`).
    pub provider: &'a str,
    /// The issuer's subject — stable and unique per issuer.
    pub subject: &'a str,
    /// The address the issuer released, if any.
    pub email: Option<&'a str>,
    /// Whether the issuer verified that address.
    pub email_verified: bool,
}

/// Why an issuer's identity did not sign anyone in, for the caller to turn into a status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdentityRefusal {
    /// The issuer released no address, or one it has not verified, and the subject is new here.
    UnverifiedEmail,
    /// The address already belongs to an account this subject is not bound to. It is reached by its
    /// own door (the magic link), never taken over by a new subject.
    AddressInUse,
}

/// Signs an issuer's identity in: the bound account, or a new account for a verified address
/// nobody here owns yet, bound to the subject from now on. See the module doc for the order.
///
/// **`tx` should be a transaction**: the account, the binding and the session the caller mints
/// next are meant to land together.
///
/// # Errors
/// `Ok(Err(refusal))` for an identity that may not sign in; [`EverNowError::Invalid`] for a
/// provider or subject the schema would refuse; [`EverNowError::Upstream`] on storage failure.
pub async fn sign_in_with_identity(
    tx: &mut PgConnection,
    identity: ExternalIdentity<'_>,
    now: OffsetDateTime,
) -> Result<core::result::Result<Account, IdentityRefusal>> {
    if !valid_provider_id(identity.provider) {
        return Err(EverNowError::invalid("unknown sign-in provider"));
    }
    if identity.subject.is_empty() || identity.subject.len() > 255 {
        return Err(EverNowError::invalid("the issuer's subject is not usable"));
    }

    if let Some(account_id) = bound_account(tx, identity.provider, identity.subject).await? {
        sqlx::query(
            "UPDATE account_identity SET last_sign_in_at = $3 WHERE provider = $1 AND subject = $2",
        )
        .bind(identity.provider)
        .bind(identity.subject)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(upstream)?;
        return account_by_id(tx, &account_id)
            .await?
            .map(Ok)
            .ok_or_else(|| EverNowError::internal("a bound account vanished"));
    }

    let Some(email) = identity
        .email
        .map(normalise_email)
        .filter(|email| identity.email_verified && plausible_email(email))
    else {
        return Ok(Err(IdentityRefusal::UnverifiedEmail));
    };
    let (account, created) = find_or_create_account(tx, &email).await?;
    if !created {
        // The address is already someone's account. The one exception is a race with this same
        // subject: two first sign-ins at once, where the other created the account (this insert
        // waited on its unique key) and has bound it by the time it committed.
        return match bound_account(tx, identity.provider, identity.subject).await? {
            Some(account_id) => account_by_id(tx, &account_id)
                .await?
                .map(Ok)
                .ok_or_else(|| EverNowError::internal("a bound account vanished")),
            None => Ok(Err(IdentityRefusal::AddressInUse)),
        };
    }

    // A brand-new account: nobody else can hold a binding to it. ON CONFLICT with no target still
    // covers both keys, and the read-back below decides.
    sqlx::query(
        "INSERT INTO account_identity (provider, subject, account_id, email_at_link, last_sign_in_at)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT DO NOTHING",
    )
    .bind(identity.provider)
    .bind(identity.subject)
    .bind(&account.id)
    .bind(&email)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;

    // Read the binding back rather than trusting the insert: whichever row exists now is the truth.
    match bound_account(tx, identity.provider, identity.subject).await? {
        Some(account_id) if account_id == account.id => Ok(Ok(account)),
        // A concurrent first sign-in of this subject bound it first; the binding wins.
        Some(account_id) => account_by_id(tx, &account_id)
            .await?
            .map(Ok)
            .ok_or_else(|| EverNowError::internal("a bound account vanished")),
        // No row for this subject means the insert hit the one-per-provider key.
        None => Ok(Err(IdentityRefusal::AddressInUse)),
    }
}

async fn bound_account(
    conn: &mut PgConnection,
    provider: &str,
    subject: &str,
) -> Result<Option<String>> {
    sqlx::query_scalar(
        "SELECT account_id FROM account_identity WHERE provider = $1 AND subject = $2",
    )
    .bind(provider)
    .bind(subject)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)
}

#[cfg(test)]
mod tests {
    use super::valid_provider_id;

    #[test]
    fn provider_ids_follow_the_schemas_check() {
        assert!(valid_provider_id("ever_id"));
        assert!(valid_provider_id("rauthy2"));
        for bad in [
            "",
            "e",
            "Ever_id",
            "ever-id",
            "1ever",
            "_ever",
            &"a".repeat(33),
        ] {
            assert!(!valid_provider_id(bad), "{bad:?} must be refused");
        }
    }
}
