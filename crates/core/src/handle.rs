// SPDX-License-Identifier: Apache-2.0
//! The root-namespace handle rule (D84, D97 §4).
//!
//! `now.ever.co/{handle}` is the profile URL, which makes handle validity a DOMAIN rule, not an
//! input format: the API must refuse a reserved, malformed or confusable name at claim time, or
//! the web layer's own enforcement is a fence with a gap behind it.
//!
//! A seller's page is `now.ever.co/@{handle}` ([`profile_path`]); the bare
//! address still answers behind `EVER_NOW_BARE_HANDLE_PAGES` until linking sites have moved, so the
//! reserved list below keeps guarding the root exactly as before.
//!
//! ⚠️ **Two deliberate copies of the RESERVED list exist and must move together with this one**:
//! `apps/web/src/reserved.ts` (the router cannot call Rust) and the constant block at the top
//! of `apps/web/serve.mjs` (plain Node cannot import TypeScript). This module is the source of
//! truth the other two cite. A name reserved here but not there — or vice versa — is a
//! namespace bleed: a page URL answering as a seller, or a seller unreachable because the web
//! layer thinks their name is a page. D84 is the policy.
//!
//! The CONFUSABLE fold ([`handle_skeleton`], [`reserved_confusable`]) has **no** web copy: D97 §4
//! rules it a claim-time defence that "lives solely in Rust" and "does not inherit D84's
//! three-copy hazard" — the router routes on the reserved *list*, not on the fold.

/// Shape: 3–30 chars, lowercase letter first, then lowercase letters, digits or hyphens.
/// ASCII-only at MVP; the length ceiling keeps handles usable in subdomains and
/// e-mail local parts later.
fn well_formed(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.len() < 3 || bytes.len() > 30 {
        return false;
    }
    if !bytes[0].is_ascii_lowercase() {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

/// Every current and planned top-level route and infrastructure path (D84 category 1), plus the
/// Ever Now brand and authority terms (category 2), a third-party-trademark seed list (category 3),
/// and generic high-value nouns held back rather than sold first-come (category 4). A new static
/// route enters THIS list (and its two copies) before it ships — that reservation-first regime is
/// what lets handles live at the root at all. Additive over time and never subtractive without a
/// ruling (D84 §b: releasing a slug is a later feature, not a file edit).
const RESERVED: &[&str] = &[
    "today",
    "tags",
    "tag",
    "daily",
    "search",
    "leaderboard",
    "blog",
    "about",
    "stats",
    "hire",
    "tos",
    "privacy",
    "docs",
    "dashboard",
    "login",
    "logout",
    "claim",
    "activate",
    "pay",
    "out",
    "api",
    "mcp",
    "rt",
    "v1",
    "og",
    "badge",
    // The printable mini-poster lives at /poster/{handle}, so the first segment is a page.
    //
    // 🔴 Reserved here, in `apps/web/src/reserved.ts` AND in `serve.mjs`. Drift between them runs
    // in the direction that costs a seller money: the API would accept a claim on `poster`, the
    // dashboard would tell them to share `now.ever.co/poster`, and both web surfaces would refuse
    // to render it because each thinks the name is a page. `apps/web/src/reserved-parity.test.ts`
    // holds the three lists together, so "all three must move together" is a check rather than an
    // instruction to whoever happens to read one file.
    "poster",
    "sitemap",
    "robots",
    "admin",
    "t",
    "l",
    "assets",
    "static",
    "_build",
    // Feature 025 (market site parity): the header/footer pages and the legal set,
    // reserved before the routes ship, plus the brand words a seller must never shadow.
    "sell",
    "buy",
    "pricing",
    "manifesto",
    "start",
    "cookies",
    "dpa",
    "subprocessors",
    "security",
    "activate",
    "legal",
    "terms",
    "market",
    "labs",
    "www",
    "app",
    "web",
    "help",
    "support",
    "settings",
    "account",
    "accounts",
    "profile",
    "profiles",
    "aup",
    "refunds",
    "refund",
    "imprint",
    "wallet",
    "wallets",
    "checkout",
    "billing",
    "invoice",
    "invoices",
    "receipts",
    "payouts",
    "payout",
    "auth",
    "oauth",
    "sso",
    "signin",
    "signup",
    "register",
    "verify",
    "reset",
    "session",
    "sessions",
    "sdk",
    "embed",
    "embeds",
    "widget",
    "widgets",
    "webhook",
    "webhooks",
    "graphql",
    "rpc",
    "rest",
    "ws",
    "grpc",
    "assistant",
    "chat",
    "voice",
    "agent-api",
    "new",
    "me",
    "my",
    "you",
    "us",
    "home",
    "index",
    "root",
    "public",
    "private",
    "internal",
    "notifications",
    "inbox",
    "messages",
    "feed",
    "activity",
    "explore",
    "discover",
    "browse",
    "directory",
    "categories",
    "category",
    "collections",
    "status",
    "health",
    "healthz",
    "metrics",
    "uptime",
    "ping",
    "debug",
    "test",
    "staging",
    "dev",
    "demo",
    "sandbox",
    "cdn",
    "media",
    "img",
    "image",
    "images",
    "files",
    "file",
    "download",
    "downloads",
    "upload",
    "uploads",
    "mail",
    "email",
    "smtp",
    "imap",
    "pop",
    "mx",
    "ns",
    "ns1",
    "ns2",
    "dns",
    "ftp",
    "sftp",
    "vpn",
    "proxy",
    "gateway",
    "favicon",
    "manifest",
    "service-worker",
    "well-known",
    "security-txt",
    "humans",
    "ads",
    "error",
    "errors",
    "404",
    "500",
    "offline",
    "maintenance",
    "ever-now",
    "evernow",
    "evernows",
    "evernowapp",
    "ever-now-app",
    "evernowcom",
    "ever-now-com",
    "evernowinc",
    "ever-now-inc",
    "ever-now-co",
    "evernowlabs",
    "ever-now-labs",
    "ever-now-team",
    "evernowteam",
    "ever-now-support",
    "ever-now-help",
    "ever-now-admin",
    "ever-now-official",
    "ever-now-staff",
    "ever-now-security",
    "ever-now-bot",
    "evernowbot",
    "evernowmarket",
    "ever-now-market",
    "everops",
    "ever-ops",
    // The company's own name, and its products' (D84 category 2, the brand). `/ever`
    // is the address a visitor types for Ever itself, and a product's name here reads as that
    // product: none is a seller's to claim. Reserved before anybody outside did. Handing one to
    // the company itself is a ruling and a later feature, not an edit to this list (D84 §b). The
    // un-hyphenated spellings need no line: the confusable fold strips hyphens, so `everworks` is
    // refused as a look-alike of `ever-works` at claim time.
    //
    // `ever-tech` is deliberately NOT here. It is a provider's page handle, claimed for its
    // workspace by the roster import (spec 046), and a reserved name can be claimed by nobody —
    // the import included.
    "ever",
    "ever-co",
    "ever-works",
    "ever-teams",
    "ever-pay",
    "ever-one",
    "ever-fire",
    "ever-zero",
    "ever-labs",
    "official",
    "officials",
    "staff",
    "team",
    "moderator",
    "moderators",
    "mod",
    "mods",
    "administrator",
    "administrators",
    "admins",
    "sysadmin",
    "operator",
    "operators",
    "abuse",
    "trust",
    "safety",
    "trustandsafety",
    // A public slug linked from the wild (sellers' markdown projections have pointed at
    // `/quality-and-trust`), so it stays unclaimable: a seller who took it would inherit that
    // traffic. Reserved in `apps/web/src/reserved.ts` too — the two lists must agree, as with
    // `poster` above.
    "quality-and-trust",
    "qualityandtrust",
    "compliance",
    "fraud",
    "risk",
    "noreply",
    "no-reply",
    "donotreply",
    "postmaster",
    "webmaster",
    "hostmaster",
    "abuse-team",
    "system",
    "systems",
    "service",
    "services",
    "bot",
    "bots",
    "daemon",
    "superuser",
    "apple",
    "google",
    "alphabet",
    "microsoft",
    "amazon",
    "aws",
    "meta",
    "facebook",
    "instagram",
    "whatsapp",
    "threads",
    "x-corp",
    "twitter",
    "tiktok",
    "bytedance",
    "netflix",
    "nvidia",
    "intel",
    "amd",
    "ibm",
    "oracle",
    "salesforce",
    "adobe",
    "tesla",
    "spacex",
    "openai",
    "anthropic",
    "deepmind",
    "huggingface",
    "stripe",
    "paypal",
    "visa",
    "mastercard",
    "amex",
    "klarna",
    "revolut",
    "wise",
    "coinbase",
    "binance",
    "github",
    "gitlab",
    "atlassian",
    "jira",
    "slack",
    "discord",
    "zoom",
    "notion",
    "figma",
    "linear",
    "vercel",
    "shopify",
    "squarespace",
    "wix",
    "wordpress",
    "cloudflare",
    "digitalocean",
    "heroku",
    "linkedin",
    "reddit",
    "pinterest",
    "snapchat",
    "twitch",
    "youtube",
    "spotify",
    "uber",
    "lyft",
    "airbnb",
    "paypalme",
    "venmo",
    "cashapp",
    "samsung",
    "sony",
    "disney",
    "nike",
    "adidas",
    "coca-cola",
    "pepsi",
    "ceo",
    "cto",
    "cfo",
    "coo",
    "cmo",
    "founder",
    "founders",
    "cofounder",
    "president",
    "director",
    "manager",
    "lawyer",
    "lawyers",
    "attorney",
    "solicitor",
    "barrister",
    "counsel",
    "legaladvice",
    "doctor",
    "doctors",
    "physician",
    "surgeon",
    "nurse",
    "dentist",
    "therapist",
    "psychologist",
    "psychiatrist",
    "accountant",
    "cpa",
    "auditor",
    "banker",
    "broker",
    "realtor",
    "agent-real-estate",
    "devs",
    "developer",
    "developers",
    "engineer",
    "engineers",
    "programmer",
    "coder",
    "hacker",
    "designer",
    "designers",
    "architect",
    "artist",
    "artists",
    "writer",
    "writers",
    "editor",
    "journalist",
    "teacher",
    "tutor",
    "professor",
    "coach",
    "mentor",
    "consultant",
    "advisor",
    "adviser",
    "expert",
    "expertise",
    "ai",
    "ml",
    "llm",
    "gpt",
    "agent",
    "agents",
    "robot",
    "automation",
    "data",
    "datascience",
    "analytics",
    "crypto",
    "blockchain",
    "web3",
    "nft",
    "defi",
    "bitcoin",
    "ethereum",
    "stablecoin",
    "startup",
    "startups",
    "vc",
    "venture",
    "investor",
    "investors",
    "angel",
    "fund",
    "funds",
    "capital",
    "marketing",
    "sales",
    "growth",
    "seo",
    "advertising",
    "pr",
    "brand",
    "branding",
    "hr",
    "recruiting",
    "recruiter",
    "talent",
    "hiring",
    "jobs",
    "job",
    "career",
    "careers",
    "finance",
    "accounting",
    "tax",
    "taxes",
    "insurance",
    "mortgage",
    "loans",
    "credit",
    "fitness",
    "trainer",
    "nutrition",
    "wellness",
    "mindfulness",
    "meditation",
    "music",
    "musician",
    "producer",
    "dj",
    "photo",
    "photography",
    "photographer",
    "video",
    "film",
    "podcast",
    "translator",
    "translation",
    "interpreter",
    "tutoring",
    "language",
    "languages",
    "time",
    "hour",
    "hours",
    "minute",
    "minutes",
    "day",
    "week",
    "month",
    "year",
    "calendar",
    "schedule",
    "booking",
    // 016 FR-074 (the profile sitemap). `/sitemap-profiles/{n}.xml` puts a new static
    // segment at the root, and the regime above says a static route enters this list BEFORE it
    // ships. The existing `sitemap` entry does not cover it: handles may contain hyphens, so
    // `sitemap-profiles` is a well-formed claimable name, and a seller holding it would own
    // `now.ever.co/sitemap-profiles` while the machine files sat one segment below them.
    "sitemap-profiles",
    "sitemaps",
];

/// The confusable fold a claim-time check reduces a handle to before comparing (D97 §4): strip
/// hyphens, then map each digit-for-letter and look-alike class to one representative —
/// {`0`,`o`}→`o`, {`1`,`l`,`i`}→`i`, {`5`,`s`}→`s`, {`3`,`e`}→`e`. The same reduction is expressed
/// in SQL for the existing-handle comparison (`ever_now_auth::handle_confusable_with_existing`) as
/// `translate(replace(lower(handle),'-',''),'01l53','oiise')` — **the two must stay identical**, or
/// a fold applied on one side and not the other lets an impersonator through.
///
/// Length is preserved (each retained byte maps to exactly one byte), so a well-formed handle's
/// skeleton stays ≥3 characters and can never collide with a one- or two-character reserved word.
#[must_use]
pub fn handle_skeleton(name: &str) -> String {
    name.chars()
        .filter(|c| *c != '-')
        .map(|c| match c.to_ascii_lowercase() {
            '0' | 'o' => 'o',
            '1' | 'l' | 'i' => 'i',
            '5' | 's' => 's',
            '3' | 'e' => 'e',
            other => other,
        })
        .collect()
}

/// The reserved word a name is a confusable of, if any (D97 §4: the fold runs against the reserved
/// list as well as against existing handles). Runs AFTER canonicalisation, like the exact reserved
/// check — a handle is already lowercase by shape, so the skeleton of `evern0w` folds to that of
/// `evernow` and is refused.
///
/// Returns the matched reserved word so a caller can name it if it wishes; `None` means the name is
/// not a look-alike of any reserved slug.
#[must_use]
pub fn reserved_confusable(name: &str) -> Option<&'static str> {
    let skeleton = handle_skeleton(name);
    RESERVED
        .iter()
        .copied()
        .find(|reserved| handle_skeleton(reserved) == skeleton)
}

/// Is this the SHAPE of a handle — whether or not it is reserved, claimed, or anybody's?
///
/// For a statement that names a handle without claiming it: a team listing a member by handle
/// (spec 030 FR-010) says "this is who they are on Ever Now", and the name need not exist. Whether it
/// may be *claimed* is [`is_claimable_handle`]'s question, and whether it *links* is decided at
/// read time by whoever renders it.
#[must_use]
pub fn is_well_formed_handle(name: &str) -> bool {
    well_formed(name)
}

/// May this name be claimed as a seller handle?
///
/// Note what is NOT here: availability, and the confusable fold. A well-formed, unreserved name
/// that some account already holds is refused by the `account.handle` unique constraint, where a
/// race cannot slip past a read-then-write; the confusable fold is a claim-time check the checkout
/// and booking paths run against both the reserved list ([`reserved_confusable`]) and existing
/// handles (`ever_now_auth::handle_confusable_with_existing`), and it deliberately does not run on
/// every routing read (D97 §4: claim-time only).
#[must_use]
pub fn is_claimable_handle(name: &str) -> bool {
    // Length ≤2 is unclaimable twice over (the shape requires 3+): restated so the
    // one-and-two-character reservation survives any future loosening of the shape.
    well_formed(name) && name.len() > 2 && !RESERVED.contains(&name)
}

/// The root-relative path of a seller's page: `/@{handle}`.
///
/// The one place the Rust side spells the page address (the web's twin
/// is `profilePath` in `apps/web/site-origin.mjs`). Every e-mail link, payout and payee profile
/// URL, share-kit URL and API `href` that names a seller's page is built from this or from
/// [`profile_url`], so the address cannot drift between surfaces. The handle is encoded exactly as
/// the web's `encodeURIComponent` encodes it, so both sides write byte-identical URLs; a claimable
/// handle never needs any of it. Paths that are not the page keep their own shape (`/og/…`,
/// `/badge/…`, `/poster/…`).
#[must_use]
pub fn profile_path(handle: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut path = String::with_capacity(handle.len() + 2);
    path.push_str("/@");
    for byte in handle.bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            )
        {
            path.push(char::from(byte));
        } else {
            path.push('%');
            path.push(char::from(HEX[usize::from(byte >> 4)]));
            path.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
    path
}

/// The absolute URL of a seller's page on the deployment at `origin` (`EVER_NOW_WEB_URL`).
///
/// A trailing slash on the origin is tolerated rather than doubled.
#[must_use]
pub fn profile_url(origin: &str, handle: &str) -> String {
    format!("{}{}", origin.trim_end_matches('/'), profile_path(handle))
}

#[cfg(test)]
mod tests {
    use super::{
        handle_skeleton, is_claimable_handle, profile_path, profile_url, reserved_confusable,
    };

    #[test]
    fn the_page_address_is_the_at_form() {
        assert_eq!(profile_path("maya-chen-4821"), "/@maya-chen-4821");
        assert_eq!(
            profile_url("https://now.ever.co", "maya"),
            "https://now.ever.co/@maya"
        );
        assert_eq!(
            profile_url("https://now.ever.co/", "maya"),
            "https://now.ever.co/@maya"
        );
        // Encoded as `encodeURIComponent` encodes one segment — never a second path segment, a
        // query or a fragment smuggled in by a name that was never claimable anyway.
        assert_eq!(profile_path("a/b?c#d"), "/@a%2Fb%3Fc%23d");
        assert_eq!(profile_path("café"), "/@caf%C3%A9");
        assert_eq!(profile_path("AZaz09-_.!~*'()"), "/@AZaz09-_.!~*'()");
    }

    #[test]
    fn the_namespace_regime_holds() {
        assert!(is_claimable_handle("maya-chen-4821"));
        assert!(is_claimable_handle("abc"));
        // Every 1–2 char string stays reserved for the premium-handle option.
        assert!(!is_claimable_handle("ab"));
        assert!(!is_claimable_handle("x"));
        // Reserved words are pages, never sellers.
        assert!(!is_claimable_handle("dashboard"));
        assert!(!is_claimable_handle("tags"));
        assert!(!is_claimable_handle("badge"));
        // Feature 025: the market's header/footer pages entered the table before they shipped.
        assert!(!is_claimable_handle("sell"));
        assert!(!is_claimable_handle("hire"));
        // The checkout lane reserved "activate" in the two web tables; the Rust table must agree.
        assert!(!is_claimable_handle("activate"));
        assert!(!is_claimable_handle("pricing"));
        assert!(!is_claimable_handle("start"));
        assert!(!is_claimable_handle("cookies"));
        assert!(!is_claimable_handle("t"));
        // Shape violations.
        assert!(!is_claimable_handle("Maya"));
        assert!(!is_claimable_handle("1abc"));
        assert!(!is_claimable_handle(""));
        assert!(!is_claimable_handle(
            "a-segment-far-too-long-to-ever-be-a-handle"
        ));
    }

    /// D84 categories 2–4: the brand, its authority terms, a trademark seed and generic high-value
    /// nouns are reserved — with a control that an ordinary compound handle is NOT, so "reserved"
    /// is not satisfied by a predicate that refuses everything.
    #[test]
    fn the_brand_and_its_neighbours_are_reserved() {
        for taken in [
            "ever-now",
            "evernow",
            "evernowmarket",
            "ever-ops",
            "everops",
            "ever-now-team",
            "official",
            "staff",
            "support",
            "admin",
            "www",
            "app",
            "web",
            "api",
            "apple",
            "google",
            "stripe",
            "marketing",
            "founder",
        ] {
            assert!(!is_claimable_handle(taken), "`{taken}` must be reserved");
        }
        // The control: a real seller's compound handle is claimable. Without it, "the brand is
        // reserved" would pass for a predicate that reserves every name on the platform.
        assert!(is_claimable_handle("wren-barlow-9z"));
        assert!(is_claimable_handle("maya-chen-4821"));
    }

    /// The company's name and its products' are nobody's to claim, in either spelling — and the
    /// provider page the roster import claims is not swept up with them.
    #[test]
    fn the_companys_names_are_reserved_and_a_providers_page_handle_is_not() {
        for taken in [
            "ever",
            "ever-co",
            "ever-works",
            "ever-teams",
            "ever-pay",
            "ever-one",
            "ever-fire",
            "ever-zero",
            "ever-labs",
            // The older reservations, still in force.
            "ever-now",
            "ever-ops",
        ] {
            assert!(!is_claimable_handle(taken), "`{taken}` must be reserved");
        }
        // The un-hyphenated spellings, and a digit for a letter, are look-alikes of a reserved
        // name: the claim refuses them by the fold, with no line of their own on the list.
        for (lookalike, of) in [
            ("everworks", "ever-works"),
            ("everteams", "ever-teams"),
            ("everpay", "ever-pay"),
            ("everco", "ever-co"),
            ("ev3r", "ever"),
            ("e-v-e-r", "ever"),
            ("ever-w0rks", "ever-works"),
        ] {
            assert_eq!(reserved_confusable(lookalike), Some(of), "{lookalike}");
        }
        // The controls. `ever-tech` is a provider's page handle, claimed for its workspace by the
        // roster import, which claims through the same rule as everybody: it must stay claimable,
        // and must not read as a look-alike of anything reserved. Nor does a handle that merely
        // begins with the company's name.
        for free in [
            "ever-tech",
            "evertech",
            "everest-guides",
            "everything-rust",
            "forever-young",
        ] {
            assert!(is_claimable_handle(free), "`{free}` must stay claimable");
            assert_eq!(reserved_confusable(free), None, "{free}");
        }
    }

    /// D97 §4: the fold reduces digit-for-letter and look-alike substitutions to one skeleton, so a
    /// name confusable with a reserved slug is caught even though it is not on the list verbatim.
    #[test]
    fn a_confusable_of_a_reserved_slug_is_named() {
        // `evern0w` and `3vernow` fold to the skeleton of `evernow`.
        assert_eq!(reserved_confusable("evern0w"), Some("ever-now"));
        assert_eq!(reserved_confusable("3vernow"), Some("ever-now"));
        assert_eq!(handle_skeleton("evern0w"), handle_skeleton("evernow"));
        // The control: an unrelated handle folds to nothing on the list, so the fold is not
        // matching everything. A one-/two-char reserved word cannot be the match (length is kept).
        assert_eq!(reserved_confusable("wren-barlow-9z"), None);
        assert_ne!(
            handle_skeleton("wren-barlow-9z"),
            handle_skeleton("evernow")
        );
    }

    /// The fold's classes, pinned so the SQL mirror in `ever_now_auth` cannot drift from it silently.
    #[test]
    fn the_skeleton_folds_the_ruled_classes() {
        assert_eq!(handle_skeleton("wren-hal1iday-4c"), "wrenhaiiiday4c");
        assert_eq!(handle_skeleton("wren-halliday-4c"), "wrenhaiiiday4c");
        // 0/o, 1/l/i, 5/s, 3/e collapse; other digits (4, 9) and letters are untouched.
        assert_eq!(handle_skeleton("o0-l1i-s5-e3"), "ooiiissee");
    }
}
