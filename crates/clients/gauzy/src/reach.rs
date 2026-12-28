// SPDX-License-Identifier: Apache-2.0
//! Where this client may connect, decided on parsed values and on every resolved address.
//!
//! # Why a seller's URL is a security boundary
//!
//! A Gauzy URL is typed by a seller, and the API (the connect test call) and the worker (every
//! write) then make requests to it from inside the deployment. Unchecked, that is a request forger
//! pointed at the deployment's own network: a pod sidecar's admin port on loopback, the cloud
//! metadata service at `169.254.169.254`, a database on `10.x` — with part of each reply echoed
//! back to the seller in an error message. So four rules, each closing one way through:
//!
//! 1. **The URL is judged parsed, never as a string** ([`check_url`]). A string prefix check took
//!    `http://10.0.0.12:9200\@localhost` for a loopback URL; every URL parser reads `\` as `/` and
//!    sends that request to `10.0.0.12`. Only `https` (and loopback `http` on a development
//!    deployment), no user info, no query, no fragment, and a path of nothing or `/api` — a `?` or
//!    a `#` in the base would swallow the `/api/…` suffix and let a seller choose the path.
//! 2. **An address literal in the URL is checked against the refused ranges** ([`is_refused`]):
//!    loopback, RFC 1918, link-local (`169.254/16`, `fe80::/10`), CGNAT (`100.64/10`), ULA
//!    (`fc00::/7`), unspecified, multicast, broadcast and reserved space, and every IPv6 form that
//!    embeds an IPv4 address (mapped, compatible, NAT64, 6to4) by the address it embeds.
//! 3. **A name is checked on every connection**, by the resolver the HTTP client uses: a name that
//!    resolves to any refused address is refused. Checking once at connect time would be undone by
//!    the next DNS answer (rebinding); the resolver is consulted for each new connection.
//! 4. **Redirects are not followed, and no proxy is used** ([`Transport`]). A Gauzy that passed the
//!    connect test could otherwise answer `307` to an internal URL on every tick, and a proxy would
//!    resolve the name where rule 3 cannot see it.
//!
//! Loopback is allowed only through [`Reach::WITH_LOOPBACK`], which the deployment grants with an
//! explicit flag on a development posture — the fake Gauzy a test runs is on loopback. Private
//! ranges are refused in every posture.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use url::{Host, Url};

use crate::{DEFAULT_TIMEOUT, GauzyError};

/// Which addresses a client may reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Reach {
    loopback: bool,
}

impl Reach {
    /// Public addresses only — every production posture.
    pub const PUBLIC: Self = Self { loopback: false };
    /// Public addresses and loopback (plain `http` allowed to loopback): a development or test
    /// deployment talking to a Gauzy on its own machine. Private ranges stay refused.
    pub const WITH_LOOPBACK: Self = Self { loopback: true };

    /// Whether loopback is reachable.
    #[must_use]
    pub const fn allows_loopback(self) -> bool {
        self.loopback
    }
}

/// Whether `ip` is an address this client refuses to connect to.
#[must_use]
pub fn is_refused(ip: IpAddr, reach: Reach) -> bool {
    match ip {
        IpAddr::V4(v4) => v4_refused(v4, reach),
        IpAddr::V6(v6) => v6_refused(v6, reach),
    }
}

fn v4_refused(ip: Ipv4Addr, reach: Reach) -> bool {
    if ip.is_loopback() {
        return !reach.loopback;
    }
    let [a, b, c, _] = ip.octets();
    ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_multicast()
        || ip.is_broadcast()
        || ip.is_documentation()
        // "This network" (0/8), CGNAT (100.64/10), IETF assignments (192.0.0/24), benchmarking
        // (198.18/15) and the reserved 240/4.
        || a == 0
        || (a == 100 && (64..=127).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (b == 18 || b == 19))
        || a >= 240
}

/// The IPv4 address an IPv6 address carries, in each form a connection can be made through.
fn embedded_v4(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    let s = ip.segments();
    let from = |high: u16, low: u16| {
        let [h1, h2] = high.to_be_bytes();
        let [l1, l2] = low.to_be_bytes();
        Ipv4Addr::new(h1, h2, l1, l2)
    };
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return Some(mapped);
    }
    // IPv4-compatible (`::a.b.c.d`), excluding `::` and `::1`, which are themselves.
    if s[..6] == [0; 6] && !(s[6] == 0 && s[7] <= 1) {
        return Some(from(s[6], s[7]));
    }
    // NAT64's well-known prefix, `64:ff9b::/96`.
    if s[0] == 0x0064 && s[1] == 0xff9b && s[2..6] == [0; 4] {
        return Some(from(s[6], s[7]));
    }
    // 6to4, `2002:aabb:ccdd::/48`.
    if s[0] == 0x2002 {
        return Some(from(s[1], s[2]));
    }
    None
}

fn v6_refused(ip: Ipv6Addr, reach: Reach) -> bool {
    if let Some(v4) = embedded_v4(ip) {
        return v4_refused(v4, reach);
    }
    if ip.is_loopback() {
        return !reach.loopback;
    }
    let first = ip.segments()[0];
    ip.is_unspecified()
        || ip.is_multicast()
        || (first & 0xffc0) == 0xfe80 // link-local, fe80::/10
        || (first & 0xffc0) == 0xfec0 // site-local (deprecated), fec0::/10
        || (first & 0xfe00) == 0xfc00 // unique local, fc00::/7
        || (first == 0x2001 && ip.segments()[1] == 0x0db8) // documentation
}

fn is_loopback_host(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(name) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            name == "localhost" || name.ends_with(".localhost")
        }
        Host::Ipv4(ip) => ip.is_loopback(),
        Host::Ipv6(ip) => {
            ip.is_loopback() || ip.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
    }
}

/// Parses a seller's Gauzy URL and applies rules 1 and 2. Returns the base every route is joined to
/// (its path set to `/api`).
///
/// # Errors
/// A sentence saying what is wrong with the URL — never the reply of anything it points at.
pub fn check_url(raw: &str, reach: Reach) -> Result<Url, String> {
    let url = Url::parse(raw.trim())
        .map_err(|_| "the Gauzy URL is not an absolute URL (https://…)".to_owned())?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err("the Gauzy URL must not carry a user name or password".to_owned());
    }
    if url.query().is_some() {
        return Err("the Gauzy URL must not carry a query (?…)".to_owned());
    }
    if url.fragment().is_some() {
        return Err("the Gauzy URL must not carry a fragment (#…)".to_owned());
    }
    if !matches!(url.path(), "" | "/" | "/api" | "/api/") {
        return Err(
            "the Gauzy URL is the address of the Gauzy API — its origin, optionally followed by /api"
                .to_owned(),
        );
    }
    let host = url
        .host()
        .ok_or_else(|| "the Gauzy URL has no host".to_owned())?;
    match url.scheme() {
        "https" => {}
        "http" if reach.loopback && is_loopback_host(&host) => {}
        _ => {
            return Err(
                "the Gauzy URL must be https:// (plain http is accepted only for a Gauzy on this \
                 machine, on a development deployment)"
                    .to_owned(),
            );
        }
    }
    let literal = match host {
        Host::Ipv4(ip) => Some(IpAddr::V4(ip)),
        Host::Ipv6(ip) => Some(IpAddr::V6(ip)),
        Host::Domain(_) => None,
    };
    if literal.is_some_and(|ip| is_refused(ip, reach)) {
        return Err(
            "the Gauzy URL names a private, loopback or link-local address, which this deployment \
             does not call"
                .to_owned(),
        );
    }
    let mut base = url;
    base.set_path("/api");
    Ok(base)
}

/// A name that resolved to an address this client refuses.
///
/// Its sentence names the host the seller typed and NOT the address it resolved to: that address
/// is the deployment's own network (`https://postgres/` would hand a seller the database's cluster
/// IP), so it stays here, for a caller that logs internally ([`Self::address`]).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "`{host}` resolves to a private, loopback or link-local address, which this connector does \
     not call"
)]
pub struct RefusedAddress {
    host: String,
    address: IpAddr,
}

impl RefusedAddress {
    /// The address the name resolved to — for an operator's log, never for the seller.
    #[must_use]
    pub fn address(&self) -> IpAddr {
        self.address
    }
}

/// Resolves `host` and applies rule 3: every address must be one this client may reach.
///
/// # Errors
/// [`RefusedAddress`] (boxed) when any address is refused; the resolver's own error otherwise.
pub async fn resolve_checked(
    host: &str,
    reach: Reach,
) -> Result<Vec<SocketAddr>, Box<dyn std::error::Error + Send + Sync>> {
    let found: Vec<SocketAddr> = tokio::net::lookup_host((host, 0)).await?.collect();
    if found.is_empty() {
        return Err(format!("`{host}` has no address").into());
    }
    if let Some(refused) = found.iter().find(|address| is_refused(address.ip(), reach)) {
        return Err(Box::new(RefusedAddress {
            host: host.to_owned(),
            address: refused.ip(),
        }));
    }
    Ok(found)
}

/// The resolver the HTTP client connects through.
#[derive(Debug, Clone, Copy)]
struct Guarded {
    reach: Reach,
}

impl reqwest::dns::Resolve for Guarded {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let reach = self.reach;
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let found = resolve_checked(&host, reach).await?;
            Ok(Box::new(found.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// The HTTP client every Gauzy call goes through, built with rules 3 and 4, and the reach it was
/// built for. Cheap to clone; connections are pooled.
#[derive(Debug, Clone)]
pub struct Transport {
    http: reqwest::Client,
    reach: Reach,
}

impl Transport {
    /// A transport for `reach`.
    ///
    /// # Errors
    /// [`GauzyError::Unavailable`] when the TLS stack cannot be initialised.
    pub fn new(reach: Reach) -> Result<Self, GauzyError> {
        let http = reqwest::Client::builder()
            .timeout(DEFAULT_TIMEOUT)
            .connect_timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .dns_resolver(Arc::new(Guarded { reach }))
            .user_agent(concat!("ever-now-gauzy-client/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|error| GauzyError::Unavailable(error.to_string()))?;
        Ok(Self { http, reach })
    }

    /// The reach this transport enforces.
    #[must_use]
    pub fn reach(&self) -> Reach {
        self.reach
    }

    pub(crate) fn http(&self) -> &reqwest::Client {
        &self.http
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, reason = "a failed expect is the test failing")]

    use std::net::IpAddr;

    use super::{Reach, check_url, is_refused, resolve_checked};

    fn refused(ip: &str) -> bool {
        is_refused(ip.parse::<IpAddr>().expect("an address"), Reach::PUBLIC)
    }

    #[test]
    fn private_loopback_link_local_and_their_embedded_forms_are_refused() {
        for ip in [
            "127.0.0.1",
            "10.0.0.12",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "224.0.0.1",
            "255.255.255.255",
            "::1",
            "::",
            "fe80::1",
            "fd00::1",
            "ff02::1",
            "::ffff:10.0.0.1",
            "::ffff:127.0.0.1",
            "64:ff9b::a9fe:a9fe",
            "2002:0a00:0001::1",
        ] {
            assert!(refused(ip), "{ip} must be refused");
        }
        // The control: public addresses pass, so the rule is not "refuse everything".
        for ip in ["8.8.8.8", "1.1.1.1", "2606:4700:4700::1111", "100.128.0.1"] {
            assert!(!refused(ip), "{ip} is public");
        }
        // Loopback, and only loopback, opens with the development reach.
        let loopback = "127.0.0.1".parse::<IpAddr>().expect("an address");
        assert!(!is_refused(loopback, Reach::WITH_LOOPBACK));
        let private = "10.0.0.1".parse::<IpAddr>().expect("an address");
        assert!(is_refused(private, Reach::WITH_LOOPBACK));
    }

    #[test]
    fn the_url_is_judged_parsed_not_as_a_string() {
        for reach in [Reach::PUBLIC, Reach::WITH_LOOPBACK] {
            // (a) the backslash: a string check reads host `localhost`, a parser `10.0.0.12`.
            assert!(check_url("http://10.0.0.12:9200\\@localhost", reach).is_err());
            assert!(check_url("https://10.0.0.12:9200\\@gauzy.example.test", reach).is_err());
            // (b) private and link-local literals, in https too.
            assert!(check_url("https://10.1.2.3", reach).is_err());
            assert!(check_url("https://169.254.169.254/", reach).is_err());
            assert!(check_url("https://[::ffff:10.0.0.1]/", reach).is_err());
            assert!(check_url("https://[fd00::1]/api", reach).is_err());
            // (c) a fragment, a query or a path would let the seller choose the request's path.
            assert!(check_url("http://127.0.0.1:15000/quitquitquit#", reach).is_err());
            assert!(check_url("https://gauzy.example.test/?x=1", reach).is_err());
            assert!(check_url("https://gauzy.example.test/#", reach).is_err());
            assert!(check_url("https://gauzy.example.test/admin", reach).is_err());
            assert!(check_url("https://user:pass@gauzy.example.test", reach).is_err());
            assert!(check_url("ftp://gauzy.example.test", reach).is_err());
            // Plain http to anything but loopback.
            assert!(check_url("http://gauzy.example.test", reach).is_err());
            // The controls: a public https origin, with or without /api, is the API base.
            for good in [
                "https://gauzy.example.test",
                "https://gauzy.example.test/",
                "https://gauzy.example.test/api",
                "https://gauzy.example.test:8443/api/",
            ] {
                let base = check_url(good, reach).expect("a public https origin");
                assert_eq!(base.path(), "/api", "{good}");
                assert!(base.query().is_none() && base.fragment().is_none());
            }
        }
        // Loopback: refused publicly, accepted (http too) on a development reach.
        assert!(check_url("http://127.0.0.1:4100", Reach::PUBLIC).is_err());
        assert!(check_url("https://127.0.0.1:4100", Reach::PUBLIC).is_err());
        assert!(check_url("http://127.0.0.1:4100", Reach::WITH_LOOPBACK).is_ok());
        assert!(check_url("http://localhost:4100/api", Reach::WITH_LOOPBACK).is_ok());
    }

    #[tokio::test]
    async fn a_name_that_resolves_to_loopback_is_refused_on_every_connection() {
        let refused = resolve_checked("localhost", Reach::PUBLIC)
            .await
            .expect_err("localhost resolves to loopback");
        assert!(refused.to_string().contains("does not call"), "{refused}");
        // The sentence names the host, never the address it resolved to —
        // and the control: the address is really there, for an operator's log.
        let detail = refused
            .downcast_ref::<super::RefusedAddress>()
            .expect("a refused address");
        assert!(detail.address().is_loopback());
        let sentence = refused.to_string();
        assert!(
            !sentence.contains(&detail.address().to_string()),
            "the resolved address leaked: {sentence}"
        );
        // The control: the development reach resolves the same name.
        assert!(
            resolve_checked("localhost", Reach::WITH_LOOPBACK)
                .await
                .is_ok()
        );
    }
}
