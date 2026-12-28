// SPDX-License-Identifier: Apache-2.0
//! The checkout hand-off's return address (spec 043).
//!
//! A seller's own front sends a buyer to the seller's Ever Now
//! profile to buy, with two things on the link: a `ref` (its own request id, spec 033 FR-009) and
//! a `return_to`, where the buyer should be offered the way back afterwards. This module decides
//! which return addresses are honoured, and it is the whole of the open-redirect question.
//!
//! # The rule
//!
//! A return address is honoured only when it parses, under the WHATWG URL rules, to:
//!
//! - the scheme `https`;
//! - no username and no password;
//! - a DNS host: not an IP literal, not `localhost`, no trailing dot — compared after lower-casing
//!   and IDNA to punycode, which is what the parser hands back;
//! - an **origin exactly equal** to one of the deployment's return origins: scheme, host and port.
//!   Never a prefix, a suffix or a substring test.
//!
//! Path, query and fragment are free. A value with a backslash, a control character or white space
//! in it is refused before it is parsed: the WHATWG rules repair those (a backslash becomes a
//! slash, a tab is dropped), and an address that needed repairing is not one a front sent on
//! purpose.
//!
//! # The return origins are the deployment's
//!
//! Spec 043 makes them a seller workspace's own list (FR-013). That part is not built. This build
//! takes them from the deployment via [`ORIGINS_ENV`]. No site can receive a return by
//! default. A deployment must name each origin explicitly. A malformed list prevents startup.
//!
//! # Checked twice
//!
//! When the checkout is prepared, before the rail is called and before a row is written
//! ([`ReturnOrigins::accept`]); and again at every read ([`ReturnOrigins::way_back`]), so removing
//! an origin withdraws every way back it gave (FR-012). The page builds its link from that read
//! and from nothing else — never from its own address bar.
//!
//! # What is added on the way back, and what it proves
//!
//! Nothing here adds anything to the address. The page does (`apps/web/src/live/checkout.js`):
//! one parameter, `ever_now_checkout`, appended as text so the rest of the front's query comes
//! back as the front wrote it. What [`ReturnOrigins::accept`] stores is the parser's own
//! serialisation, which leaves a query as it was written; a test below holds that. The parameter
//! says which sentence the front should show first.
//! It proves nothing, and neither does arriving from this site: anybody holding the id and read
//! token of their OWN booked checkout can send another person to an accepted address with
//! `booked` on it. A front that needs to know a sale happened reads the `time.slot_won` event.

use url::{Host, Url};

/// The variable a deployment names its return origins in: `https` origins, separated by commas or
/// white space. An unset or empty value allows no origins.
pub const ORIGINS_ENV: &str = "EVER_NOW_HANDOFF_RETURN_ORIGINS";

/// A deployment opts into each return origin, including sites run by Ever.
pub const DEFAULT_ORIGINS: [&str; 0] = [];

/// How many return origins a deployment may name.
pub const MAX_ORIGINS: usize = 32;

/// The longest return address accepted, in bytes (FR-004).
pub const RETURN_TO_MAX: usize = ever_now_checkout::prepare::RETURN_TO_MAX;

/// The code every refusal of a return address carries (FR-005, FR-006).
pub const REFUSAL_CODE: &str = "return_not_allowed";

/// A deployment's return origins, normalised: `https://host` or `https://host:port`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReturnOrigins(Vec<String>);

/// A way back that is honoured now: the address, and the host to name it by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WayBack {
    /// The stored, validated address.
    pub return_to: String,
    /// The host Ever Now parsed from it — what "Back to …" names. Never text a front supplied.
    pub label: String,
}

/// A URL's origin under this module's rule, or why it has none.
fn origin_of(url: &Url) -> Result<String, &'static str> {
    if url.scheme() != "https" {
        return Err("it is not an https address");
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("it carries a username or a password");
    }
    let host = match url.host() {
        Some(Host::Domain(host)) => host,
        Some(Host::Ipv4(_) | Host::Ipv6(_)) => return Err("its host is an IP address"),
        None => return Err("it has no host"),
    };
    if host.ends_with('.') || host == "localhost" || !host.contains('.') {
        return Err("its host is not a public DNS name");
    }
    Ok(match url.port() {
        Some(port) => format!("https://{host}:{port}"),
        None => format!("https://{host}"),
    })
}

/// Whether `raw` carries a character the WHATWG parser would repair instead of refuse.
fn needs_repair(raw: &str) -> bool {
    raw.chars()
        .any(|c| c == '\\' || c.is_control() || c.is_whitespace())
}

impl ReturnOrigins {
    /// No return origins: every return address is refused.
    #[must_use]
    pub const fn none() -> Self {
        Self(Vec::new())
    }

    /// [`DEFAULT_ORIGINS`].
    #[must_use]
    pub fn defaults() -> Self {
        Self::none()
    }

    /// The origins a deployment names, from the value of [`ORIGINS_ENV`]: `None` (unset) is the
    /// defaults, an empty value is none at all.
    ///
    /// # Errors
    /// A sentence naming the entry that is not an origin: not `https`, with a path, a query, a
    /// fragment or credentials, with an IP or a local host, a wildcard, or more than
    /// [`MAX_ORIGINS`] of them. A deployment refuses to boot on it.
    pub fn from_config(value: Option<&str>) -> Result<Self, String> {
        let Some(value) = value else {
            return Ok(Self::defaults());
        };
        let mut origins = Vec::new();
        for entry in value
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|entry| !entry.is_empty())
        {
            let refuse = |why: &str| {
                format!(
                    "{ORIGINS_ENV}: `{entry}` is not a return origin ({why}). Name each as https://host or https://host:port"
                )
            };
            if needs_repair(entry) || entry.contains('*') {
                return Err(refuse("it has a character an origin cannot"));
            }
            let url = Url::parse(entry).map_err(|_| refuse("it is not an address"))?;
            let origin = origin_of(&url).map_err(refuse)?;
            if url.path() != "/" || url.query().is_some() || url.fragment().is_some() {
                return Err(refuse("an origin has no path, query or fragment"));
            }
            if !origins.contains(&origin) {
                origins.push(origin);
            }
        }
        if origins.len() > MAX_ORIGINS {
            return Err(format!(
                "{ORIGINS_ENV}: at most {MAX_ORIGINS} return origins, and this names {}",
                origins.len()
            ));
        }
        Ok(Self(origins))
    }

    /// [`Self::from_config`] over the process environment.
    ///
    /// # Errors
    /// As [`Self::from_config`].
    pub fn from_env() -> Result<Self, String> {
        Self::from_config(std::env::var(ORIGINS_ENV).ok().as_deref())
    }

    /// The origins, normalised, in the order they were named.
    #[must_use]
    pub fn as_slice(&self) -> &[String] {
        &self.0
    }

    /// The origin of `url` when it is one of these.
    fn allowed(&self, url: &Url) -> Result<String, &'static str> {
        let origin = origin_of(url)?;
        if self.0.contains(&origin) {
            Ok(origin)
        } else {
            Err("its origin is not one of this deployment's return origins")
        }
    }

    /// Validates the return address a checkout was asked with, and gives back the form that is
    /// stored: the address as the parser serialises it (host lower-cased and in punycode).
    ///
    /// # Errors
    /// The refusal's sentence, led by [`REFUSAL_CODE`]. It never echoes the address: a refusal is
    /// read by whoever sent the link, and the value may be somebody's attempt at an injection.
    pub fn accept(&self, raw: &str) -> Result<String, String> {
        let refuse = |why: &str| format!("{REFUSAL_CODE}: the return address is refused: {why}");
        if raw.len() > RETURN_TO_MAX {
            return Err(refuse(&format!("it is longer than {RETURN_TO_MAX} bytes")));
        }
        if needs_repair(raw) {
            return Err(refuse(
                "it has a backslash, a control character or white space in it",
            ));
        }
        let url = Url::parse(raw).map_err(|_| refuse("it is not an absolute address"))?;
        self.allowed(&url).map_err(refuse)?;
        let stored = String::from(url);
        if stored.len() > RETURN_TO_MAX {
            return Err(refuse(&format!("it is longer than {RETURN_TO_MAX} bytes")));
        }
        Ok(stored)
    }

    /// The way back a stored return address still gives, or `None`: for no address, and for one
    /// whose origin is no longer one of the deployment's (FR-012).
    #[must_use]
    pub fn way_back(&self, stored: Option<&str>) -> Option<WayBack> {
        let stored = stored?;
        if stored.len() > RETURN_TO_MAX || needs_repair(stored) {
            return None;
        }
        let url = Url::parse(stored).ok()?;
        self.allowed(&url).ok()?;
        let label = match (url.host_str(), url.port()) {
            (Some(host), Some(port)) => format!("{host}:{port}"),
            (Some(host), None) => host.to_owned(),
            (None, _) => return None,
        };
        Some(WayBack {
            return_to: String::from(url),
            label,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_ORIGINS, RETURN_TO_MAX, ReturnOrigins};

    fn ever() -> ReturnOrigins {
        ReturnOrigins::from_config(Some(
            "https://app.ever.tech,https://ever.tech,https://ever.co",
        ))
        .expect("test origins")
    }

    /// Spec 043 FR-006's corpus, and more of the same kind: each is refused, and the control —
    /// the same origin written the way a person types it — is accepted (SC-002: no false accept,
    /// no false refusal).
    #[test]
    fn the_hostile_corpus_is_refused_and_the_control_is_accepted() {
        let long = format!(
            "https://app.ever.tech/{}",
            "a".repeat(RETURN_TO_MAX + 1 - "https://app.ever.tech/".len())
        );
        assert_eq!(long.len(), RETURN_TO_MAX + 1);
        let hostile = [
            // Another host that merely contains, starts with or ends with an allowed one.
            "https://app.ever.tech.evil.example",
            "https://evil.example/?u=https://app.ever.tech",
            "https://evil.example/https://app.ever.tech",
            "https://evilever.tech/",
            "https://ever.tech.evil.example/",
            "https://app-ever.tech/",
            "https://xapp.ever.tech/",
            "https://ever.company/",
            // Credentials, and the backslash that makes a browser read a different host.
            "https://app.ever.tech@evil.example",
            "https://user:secret@app.ever.tech/",
            "https://app.ever.tech\\@evil.example",
            "https:\\\\app.ever.tech/",
            // Not absolute, or another scheme.
            "//app.ever.tech",
            "/hires/x",
            "app.ever.tech/hires/x",
            "javascript:alert(1)",
            "javascript://app.ever.tech/%0aalert(1)",
            "data:text/html,x",
            "http://app.ever.tech",
            "ftp://app.ever.tech/",
            // The same host on another port, with a trailing dot, or spelled in another script.
            "https://app.ever.tech:8443",
            "https://app.ever.tech:443.evil.example/",
            "https://app.ever.tech.",
            "https://app.ever.tech./hires/x",
            "https://\u{0435}ver.tech/",
            "https://app.\u{0435}ver.tech/",
            // An address that is no DNS name.
            "https://127.0.0.1",
            "https://[::1]/",
            "https://2130706433/",
            "https://localhost/",
            // What a parser would repair rather than refuse.
            "https://app.ever.tech/\thires",
            "https://app.ever.tech/\nhires",
            " https://app.ever.tech/hires/x",
            "https://app.ever.tech/hires/x ",
            "https://app.ever.tech /hires/x",
            "",
        ];
        for address in hostile.iter().copied().chain([long.as_str()]) {
            let refused = ever()
                .accept(address)
                .expect_err(&format!("`{address}` was accepted"));
            assert!(
                refused.starts_with("return_not_allowed: "),
                "{address}: {refused}"
            );
            assert!(
                address.is_empty() || !refused.contains(address),
                "a refusal never echoes the address: {refused}"
            );
        }

        // The controls.
        assert_eq!(
            ever().accept("https://APP.Ever.Tech/hires/x").as_deref(),
            Ok("https://app.ever.tech/hires/x")
        );
        assert_eq!(
            ever()
                .accept("https://app.ever.tech/hires/01JDQ3X8F2?tab=mine#top")
                .as_deref(),
            Ok("https://app.ever.tech/hires/01JDQ3X8F2?tab=mine#top")
        );
        assert_eq!(
            ever().accept("https://ever.tech").as_deref(),
            Ok("https://ever.tech/")
        );
        assert_eq!(
            ever().accept("https://ever.co:443/@ever-tech").as_deref(),
            Ok("https://ever.co/@ever-tech"),
            "the default port is the origin's own"
        );
        let just_fits = format!(
            "https://app.ever.tech/{}",
            "a".repeat(RETURN_TO_MAX - "https://app.ever.tech/".len())
        );
        assert_eq!(just_fits.len(), RETURN_TO_MAX);
        assert!(ever().accept(&just_fits).is_ok());
    }

    /// The front's path, query and fragment are stored as the front wrote them: the page appends
    /// its one parameter as text and sends the buyer to the result, so an address that was
    /// re-encoded on the way in would come back as one the front may not recognise.
    #[test]
    fn an_accepted_address_keeps_its_query_as_the_front_wrote_it() {
        for written in [
            "https://app.ever.tech/hires/01JDQ3X8F2?next=/a/b&flag&q=a%20b&plus=1+1&e=%C3%A9",
            "https://app.ever.tech/hires/01JDQ3X8F2?a=1&&b=2#/route?x=1",
            "https://app.ever.tech/hires/01JDQ3X8F2?",
            "https://ever.co/@nora-p?tab=hire#top",
        ] {
            let stored = ever().accept(written).expect(written);
            assert_eq!(stored, written);
            // And the read hands back the same bytes again.
            let back = ever().way_back(Some(&stored)).expect(written);
            assert_eq!(back.return_to, written);
        }
        // The one thing the parser adds: the path of an address that had none.
        assert_eq!(
            ever().accept("https://app.ever.tech").as_deref(),
            Ok("https://app.ever.tech/")
        );
    }

    /// An origin is its scheme, host AND port: a deployment that names a port honours that port
    /// and no other, and an origin honoured for one list is not honoured for another.
    #[test]
    fn an_origin_is_matched_exactly_and_only_in_its_own_list() {
        let staging =
            ReturnOrigins::from_config(Some("https://app-stage.ever.tech:8443")).expect("one");
        assert_eq!(
            staging
                .accept("https://app-stage.ever.tech:8443/hires")
                .as_deref(),
            Ok("https://app-stage.ever.tech:8443/hires")
        );
        assert!(staging.accept("https://app-stage.ever.tech/hires").is_err());
        assert!(staging.accept("https://app.ever.tech/hires").is_err());
        assert!(
            ever()
                .accept("https://app-stage.ever.tech:8443/hires")
                .is_err()
        );
        // With no origins, nothing is honoured — the control for "the list is what decides".
        assert!(
            ReturnOrigins::none()
                .accept("https://app.ever.tech/")
                .is_err()
        );
    }

    #[test]
    fn only_explicitly_configured_origins_allow_checkout_returns() {
        let address = "https://app.ever.tech/hires/x";
        for config in [None, Some(""), Some("   ")] {
            let origins = ReturnOrigins::from_config(config).expect("disabled");
            assert!(origins.as_slice().is_empty());
            assert!(origins.accept(address).is_err());
            assert_eq!(origins.way_back(Some(address)), None);
        }
        let configured = ever();
        assert!(configured.accept(address).is_ok());
        assert!(configured.way_back(Some(address)).is_some());
    }

    #[test]
    fn the_deployments_list_is_parsed_strictly() {
        assert!(
            ReturnOrigins::from_config(Some(""))
                .expect("empty")
                .as_slice()
                .is_empty(),
            "set and empty switches the return off"
        );
        assert_eq!(
            ReturnOrigins::from_config(Some(
                " https://APP.Ever.Tech/ , https://ever.co:443\nhttps://app.ever.tech "
            ))
            .expect("three entries, two origins")
            .as_slice(),
            ["https://app.ever.tech", "https://ever.co"],
            "normalised, and named once"
        );
        for bad in [
            "http://app.ever.tech",
            "app.ever.tech",
            "https://app.ever.tech/hires",
            "https://app.ever.tech/?x=1",
            "https://app.ever.tech/#x",
            "https://*.ever.tech",
            "https://user@app.ever.tech",
            "https://127.0.0.1",
            "https://localhost",
            "https://app.ever.tech.",
        ] {
            let refused = ReturnOrigins::from_config(Some(bad))
                .expect_err(&format!("`{bad}` was taken as an origin"));
            assert!(
                refused.starts_with("EVER_NOW_HANDOFF_RETURN_ORIGINS: "),
                "{refused}"
            );
        }
        let many = (0..=MAX_ORIGINS)
            .map(|n| format!("https://front-{n}.example.com"))
            .collect::<Vec<_>>()
            .join(",");
        assert!(ReturnOrigins::from_config(Some(&many)).is_err());
    }

    /// The read re-checks: a stored address gives a way back only while its origin is still one
    /// of the deployment's, and names it by the host that was parsed.
    #[test]
    fn a_way_back_is_given_only_while_its_origin_is_still_named() {
        let stored = ever()
            .accept("https://APP.ever.tech/hires/x?y=1")
            .expect("accepted");
        let back = ever().way_back(Some(&stored)).expect("still named");
        assert_eq!(back.return_to, "https://app.ever.tech/hires/x?y=1");
        assert_eq!(back.label, "app.ever.tech");
        // The origin was removed since.
        let narrowed = ReturnOrigins::from_config(Some("https://ever.co")).expect("one");
        assert_eq!(narrowed.way_back(Some(&stored)), None);
        assert_eq!(ReturnOrigins::none().way_back(Some(&stored)), None);
        // No address, and a row somebody wrote around the route.
        assert_eq!(ever().way_back(None), None);
        assert_eq!(ever().way_back(Some("https://evil.example/")), None);
        assert_eq!(ever().way_back(Some("javascript:alert(1)")), None);
        // A port is part of the name a buyer is shown.
        let ported = ReturnOrigins::from_config(Some("https://app.ever.tech:8443")).expect("one");
        assert_eq!(
            ported
                .way_back(Some("https://app.ever.tech:8443/x"))
                .expect("named")
                .label,
            "app.ever.tech:8443"
        );
    }
}
