// SPDX-License-Identifier: Apache-2.0
//! Connect-to-verify (D58, spec 018 US4) — the only writer of a link's `verified_at`.
//!
//! # What the checkmark means, and why that constrains the code
//!
//! D58 rules that verification is **earned through a Connect flow, never claimed in an editor**.
//! This module is what sets the column, and it is deliberately the only thing that can. That is
//! the whole value of the
//! mark: a badge a seller can type is decoration, and decoration on a marketplace profile is a
//! lie with a tick next to it.
//!
//! So three rules are enforced here rather than trusted:
//!
//! 1. **A proof binds to the link it proves.** [`mark_verified`] writes only when the link belongs
//!    to that seller, is of the provider's own kind, and points at the account the proof names.
//!    Signing in to GitHub proves you hold *an* account; it does not prove you hold the one your
//!    card links to.
//! 2. **The evidence is the provider's immutable subject id, not the username.** 018 US4.4: a
//!    renamed account keeps its badge, and a new holder of the abandoned username inherits
//!    nothing. Only an id nobody can take over can express that, so the id is what is stored and
//!    what is compared on re-derivation. The login is kept beside it for display and is allowed
//!    to go stale.
//! 3. **An unconfigured deployment has no flow, and therefore no badge.** [`ConnectConfig`] is
//!    `None` without both halves of a real OAuth app, and there is deliberately no local stub that
//!    "succeeds" — see the note below.
//!
//! # 🛑 On this deployment, GitHub verification is OFF, and that is a finding rather than an
//! # oversight
//!
//! Two GitHub OAuth apps already exist for Ever Now, and
//! **neither can complete this flow**: both were created for the *previous* Ever Now platform and
//! their authorization callback URLs point at Clerk (`https://clerk.ever.co/v1/oauth_callback`
//! and the Clerk dev FAPI). A classic GitHub OAuth App allows exactly one callback URL, so using
//! those credentials here would send every seller to Clerk and fail. Repointing a live production
//! app's callback is an operations decision, not a build decision.
//!
//! The flow is therefore wired, tested, and **switched off by absent configuration** — which is
//! the honest state, and the one thing that must never be done instead is stubbing a "verified"
//! mark so the happy path can be demonstrated locally.
//!
//! # What is deliberately not here yet
//!
//! The code-for-token exchange itself. Everything up to it is real — configuration, the authorize
//! URL, the state parameter, the binding rules, the write — and the exchange is a single HTTP call
//! that cannot be written honestly against credentials that cannot be used. The seam it lands in
//! is a `ConnectConfig` method — deliberately not stubbed, so no code path can reach a `Proof`
//! without a real exchange — and its shape is already fixed by [`Proof`], which is what the rest of
//! the system consumes.

use ever_now_core::{EverNowError, Result};
use sqlx::PgConnection;
use time::OffsetDateTime;

/// A platform a link can be verified against (D58).
///
/// One today. The enum exists rather than a bare `"github"` because the binding rule below is
/// per-provider — what counts as "the account this link points at" is a different string
/// operation for each — and a match arm is where that difference belongs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    /// GitHub. Verifies a link of kind `github`.
    GitHub,
}

impl Provider {
    /// The wire name, and the value stored in `verified_provider`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::GitHub => "github",
        }
    }

    /// The `LINK_KINDS` value this provider can verify.
    #[must_use]
    pub const fn link_kind(self) -> &'static str {
        match self {
            Self::GitHub => "github",
        }
    }

    /// Whether `url` points at `login`'s account on this provider.
    ///
    /// # Why this is a parse rather than a `contains`
    ///
    /// `url.contains("maya")` is true of `https://github.com/mallory/maya-is-a-fraud`, and a
    /// badge issued on that is a badge issued for somebody else's repository name. The host must
    /// be GitHub itself and the FIRST path segment must be the login, compared case-insensitively
    /// because GitHub logins are.
    #[must_use]
    pub fn url_names(self, url: &str, login: &str) -> bool {
        match self {
            Self::GitHub => {
                let rest = url
                    .strip_prefix("https://github.com/")
                    .or_else(|| url.strip_prefix("http://github.com/"))
                    .or_else(|| url.strip_prefix("https://www.github.com/"))
                    .unwrap_or("");
                let first = rest.split(['/', '?', '#']).next().unwrap_or("");
                !first.is_empty() && first.eq_ignore_ascii_case(login)
            }
        }
    }
}

/// What a completed Connect flow proved.
///
/// Constructed by the code-for-token exchange in production (the seam described in the module
/// note, not written yet). It is a plain struct rather than an
/// opaque token because the guarantee this module offers is **not** "only I can build a `Proof`" —
/// a test, and later a second provider, must be able to — it is that [`mark_verified`] refuses a
/// proof that does not bind to the link. A type that could only be built one way would move the
/// guarantee somewhere a test cannot see it, and the binding is the part that actually protects a
/// seller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proof {
    /// Which platform proved it.
    pub provider: Provider,
    /// The provider's **immutable** account id (018 US4.4). GitHub's numeric `id`, not `login`.
    pub subject: String,
    /// The username at the moment of the proof. Display only; allowed to go stale.
    pub login: String,
}

impl Proof {
    /// Builds a proof.
    #[must_use]
    pub fn new(provider: Provider, subject: impl Into<String>, login: impl Into<String>) -> Self {
        Self {
            provider,
            subject: subject.into(),
            login: login.into(),
        }
    }
}

/// The OAuth app a deployment connects through.
///
/// `None` unless BOTH halves are present: half a credential is not a credential, and a flow that
/// started with a client id and no secret would fail at the exchange, after sending the seller to
/// GitHub — a worse failure than refusing before they left.
#[derive(Debug, Clone)]
pub struct ConnectConfig {
    provider: Provider,
    client_id: String,
    /// Never rendered, never logged, never in a URL a browser sees. It exists for the exchange.
    client_secret: String,
    redirect_uri: String,
}

impl ConnectConfig {
    /// Builds the configuration from parts, or `None` when the deployment has no OAuth app.
    #[must_use]
    pub fn from_parts(
        provider: Provider,
        client_id: Option<&str>,
        client_secret: Option<&str>,
        redirect_uri: &str,
    ) -> Option<Self> {
        let id = client_id?.trim().to_owned();
        let secret = client_secret?.trim().to_owned();
        if id.is_empty() || secret.is_empty() || redirect_uri.is_empty() {
            return None;
        }
        Some(Self {
            provider,
            client_id: id,
            client_secret: secret,
            redirect_uri: redirect_uri.to_owned(),
        })
    }

    /// Reads the configuration from the environment, or `None`.
    ///
    /// Read ONCE at boot by the composition root, like every other posture flag, so a deployment
    /// cannot drift into — or out of — offering verification at runtime.
    #[must_use]
    pub fn from_env(provider: Provider, redirect_uri: &str) -> Option<Self> {
        let (id_var, secret_var) = match provider {
            Provider::GitHub => ("EVER_NOW_GITHUB_CLIENT_ID", "EVER_NOW_GITHUB_CLIENT_SECRET"),
        };
        let id = std::env::var(id_var).ok();
        let secret = std::env::var(secret_var).ok();
        Self::from_parts(provider, id.as_deref(), secret.as_deref(), redirect_uri)
    }

    /// Which provider this configuration is for.
    #[must_use]
    pub const fn provider(&self) -> Provider {
        self.provider
    }

    /// Where to send the seller's browser.
    ///
    /// `state` is the caller's CSRF token: it must be minted per attempt, stored against the
    /// session, and compared on the way back. This function does not mint it, because a value
    /// that has to be remembered belongs to whatever can remember it.
    ///
    /// The secret is not here and must never be: this string ends up in a browser's address bar.
    #[must_use]
    pub fn authorize_url(&self, state: &str) -> String {
        match self.provider {
            Provider::GitHub => format!(
                "https://github.com/login/oauth/authorize?client_id={}&redirect_uri={}&scope=read:user&state={}",
                urlencode(&self.client_id),
                urlencode(&self.redirect_uri),
                urlencode(state),
            ),
        }
    }

    /// The secret, for the code exchange and nothing else.
    ///
    /// Deliberately a method rather than a public field, so every use site is greppable.
    #[must_use]
    pub fn client_secret(&self) -> &str {
        &self.client_secret
    }

    /// Can this build finish what [`Self::authorize_url`] starts?
    ///
    /// **`false` today, and that is the honest answer rather than a placeholder.** The
    /// code-for-token exchange and the callback route are the two halves that are not written
    /// (see the module note: they cannot be written honestly against credentials that cannot be
    /// used). Everything before them is real.
    ///
    /// # Why a build asks this instead of just handing out the URL
    ///
    /// Configuration alone is not readiness. An operator who sets `EVER_NOW_GITHUB_CLIENT_ID` and
    /// `EVER_NOW_GITHUB_CLIENT_SECRET` today would turn on a flow that sends a seller to GitHub,
    /// takes their consent, and returns them to a route that does not exist — a dead end that
    /// spends the seller's trust and issues nothing. A refusal that says *which half is missing*
    /// costs that operator one message and no round trip.
    ///
    /// It is deliberately a hard-coded `false` and not a feature flag: a flag would let a
    /// deployment claim readiness that no code in this build can deliver. When the exchange
    /// lands, this returns `true` because the exchange exists, and the guard disappears with the
    /// condition it describes.
    #[must_use]
    pub const fn can_complete(&self) -> bool {
        false
    }

    /// The sentence an operator reads when [`Self::can_complete`] is false.
    ///
    /// Written for the person who set the two variables and expected a working flow, so it says
    /// what IS configured, what is not, and that nothing was marked verified.
    #[must_use]
    pub const fn incomplete_reason() -> &'static str {
        "this deployment has a GitHub OAuth app configured, but this build cannot finish the \
         Connect flow: the code-for-token exchange and its callback route are not implemented \
         yet. You are not being sent to GitHub for a round trip that would end on a missing \
         page, and nothing has been marked verified."
    }
}

/// Minimal percent-encoding for a query value.
///
/// Small on purpose: the only values that pass through it are a client id, a redirect URI and a
/// state token, all of which are ours. Anything unreserved goes through untouched; everything
/// else is escaped, which is the safe direction to be wrong in.
fn urlencode(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            // Two hex digits, written by hand rather than through `format!` — a `write!` into a
            // `String` cannot fail and its `Result` would only ever be discarded.
            other => {
                out.push('%');
                out.push(HEX[usize::from(other >> 4)] as char);
                out.push(HEX[usize::from(other & 0x0f)] as char);
            }
        }
    }
    out
}

/// Marks one link verified, if the proof binds to it. **The only writer of `verified_at`.**
///
/// Returns whether a row was written. A proof that does not bind writes nothing and is not an
/// error: a seller who connects the wrong account has not done anything wrong, and the caller
/// tells them what happened. An `Err` here means the database failed.
///
/// The `WHERE` clause is the enforcement, and it is in SQL rather than in a preceding `SELECT`
/// deliberately: a check-then-write would let the link change between the two, and the row that
/// then got the badge would not be the row that was checked.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn mark_verified(
    conn: &mut PgConnection,
    handle: &str,
    link_id: &str,
    proof: &Proof,
) -> Result<bool> {
    // The account binding cannot be expressed in SQL — it is a URL parse — so it is done here,
    // against the row's own URL, and the row is re-identified by the same three keys in the
    // `UPDATE`. Reading the URL first is safe because the `UPDATE` re-checks everything that
    // decides authority (handle, id, kind) and the URL itself.
    let Some(row) = sqlx::query_scalar::<_, String>(
        "SELECT url FROM p_profiles.link WHERE id = $1 AND handle = $2 AND kind = $3",
    )
    .bind(link_id)
    .bind(handle)
    .bind(proof.provider.link_kind())
    .fetch_optional(&mut *conn)
    .await
    .map_err(|error| EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    })?
    else {
        // Not this seller's link, or not a link of this provider's kind.
        return Ok(false);
    };
    if !proof.provider.url_names(&row, &proof.login) {
        return Ok(false);
    }

    let done = sqlx::query(
        "UPDATE p_profiles.link
         SET verified_at = $4, verified_provider = $5, verified_subject = $6, verified_login = $7
         WHERE id = $1 AND handle = $2 AND kind = $3 AND url = $8",
    )
    .bind(link_id)
    .bind(handle)
    .bind(proof.provider.link_kind())
    .bind(OffsetDateTime::now_utc())
    .bind(proof.provider.as_str())
    .bind(&proof.subject)
    .bind(&proof.login)
    .bind(&row)
    .execute(&mut *conn)
    .await
    .map_err(|error| EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    })?;

    if done.rows_affected() == 0 {
        return Ok(false);
    }

    // A badge is part of the public card, so issuing one moves the version (018 US6.1 / US4.5) —
    // otherwise the tick appears in the database and every cached representation keeps showing
    // the card without it.
    sqlx::query(
        "UPDATE p_profiles.profile SET version = version + 1, updated_at = now() WHERE handle = $1",
    )
    .bind(handle)
    .execute(&mut *conn)
    .await
    .map_err(|error| EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    })?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::{Provider, urlencode};

    #[test]
    fn a_github_link_names_its_account_and_nobody_elses() {
        let github = Provider::GitHub;
        assert!(github.url_names("https://github.com/maya", "maya"));
        assert!(
            github.url_names("https://github.com/Maya", "maya"),
            "logins are case-insensitive"
        );
        assert!(github.url_names("https://github.com/maya/", "maya"));
        assert!(github.url_names("https://github.com/maya?tab=repositories", "maya"));

        // The shapes a `contains` check would wave through — each of them a badge for the wrong
        // person on somebody else's page.
        assert!(!github.url_names("https://github.com/mallory/maya-is-a-fraud", "maya"));
        assert!(!github.url_names("https://github.com/mallory#maya", "maya"));
        assert!(!github.url_names("https://gitlab.com/maya", "maya"));
        assert!(!github.url_names("https://github.com.evil.example/maya", "maya"));
        assert!(!github.url_names("https://github.com/", "maya"));
    }

    #[test]
    fn the_authorize_url_escapes_what_it_carries() {
        assert_eq!(
            urlencode("https://now.ever.co/cb?x=1"),
            "https%3A%2F%2Fnow.ever.co%2Fcb%3Fx%3D1"
        );
        // The control: an unreserved string is untouched, so the escaping above is not simply
        // "escape everything and hope".
        assert_eq!(urlencode("state-123_abc.~"), "state-123_abc.~");
    }
}
