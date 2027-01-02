// SPDX-License-Identifier: Apache-2.0
//! Which company a work e-mail belongs to (spec 040 FR-005).
//!
//! # Why the lists are written here
//!
//! The well-known list of public suffixes is under a licence this repository does not take in, and no
//! permissively licensed equivalent was found, so the suffixes with more than one label are listed
//! below. One that is missing makes each of its names a company of its own, which is the safe
//! mistake: `acme.co.xx` and `globex.co.xx` are never merged into one `co.xx` that would lock the
//! second of them out.
//!
//! # A free mail address is not a company
//!
//! Everybody at a free mail provider shares its domain, so the domain would say that every one of
//! them had already had a trial. There the key is the whole address, and the seller is asked to
//! approve it knowing that.

/// What a work e-mail says about the applicant's company.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Company {
    /// The registrable domain, or the whole address at a free mail provider.
    pub key: String,
    /// Whether the address is at a free mail provider.
    pub free_mail: bool,
}

/// The company behind `email`, or `None` when the address names no domain.
#[must_use]
pub fn company_of(email: &str) -> Option<Company> {
    let email = email.trim().to_ascii_lowercase();
    let (local, domain) = email.rsplit_once('@')?;
    let domain = domain.trim_end_matches('.');
    if local.is_empty() || !domain.contains('.') || domain.split('.').any(str::is_empty) {
        return None;
    }
    let registrable = registrable(domain);
    if is_free_mail(registrable) {
        return Some(Company {
            key: format!("{local}@{domain}"),
            free_mail: true,
        });
    }
    Some(Company {
        key: registrable.to_owned(),
        free_mail: false,
    })
}

/// The name somebody registered: one label more than the public suffix.
fn registrable(domain: &str) -> &str {
    let last_labels = |count: usize| {
        domain
            .rmatch_indices('.')
            .nth(count - 1)
            .map_or(domain, |(dot, _)| &domain[dot + 1..])
    };
    let suffix_labels = if is_second_level_suffix(last_labels(2)) {
        2
    } else {
        1
    };
    last_labels(suffix_labels + 1)
}

/// Whether `name`, two labels, is a suffix names are registered under rather than a name.
fn is_second_level_suffix(name: &str) -> bool {
    let Some((label, country)) = name.split_once('.') else {
        return false;
    };
    SECOND_LEVEL
        .iter()
        .any(|(code, labels)| *code == country && labels.contains(&label))
}

/// Whether anybody can open a mailbox at `domain`.
fn is_free_mail(domain: &str) -> bool {
    if FREE_MAIL.contains(&domain) {
        return true;
    }
    // The providers that run one name under many countries: `name.com`, `name.fr`, `name.co.uk`.
    let Some((name, suffix)) = domain.split_once('.') else {
        return false;
    };
    let under_a_country = suffix.len() == 2 || is_second_level_suffix(suffix);
    FREE_MAIL_NAMES.contains(&name) && (suffix == "com" || under_a_country)
}

/// Free mail providers known by one name in every country they serve.
const FREE_MAIL_NAMES: &[&str] = &[
    "yahoo",
    "hotmail",
    "live",
    "outlook",
    "msn",
    "gmx",
    "yandex",
    "googlemail",
    "windowslive",
];

/// Free mail providers, by domain.
const FREE_MAIL: &[&str] = &[
    "126.com",
    "139.com",
    "163.com",
    "abv.bg",
    "alice.it",
    "aol.com",
    "appleid.com",
    "att.net",
    "bigpond.com",
    "bk.ru",
    "bluewin.ch",
    "bol.com.br",
    "btinternet.com",
    "centrum.cz",
    "comcast.net",
    "cox.net",
    "daum.net",
    "duck.com",
    "email.cz",
    "fastmail.com",
    "fastmail.fm",
    "foxmail.com",
    "free.fr",
    "freenet.de",
    "gmail.com",
    "gmx.net",
    "hanmail.net",
    "hey.com",
    "hushmail.com",
    "i.ua",
    "icloud.com",
    "inbox.lv",
    "inbox.ru",
    "interia.pl",
    "internet.ru",
    "laposte.net",
    "libero.it",
    "list.ru",
    "mac.com",
    "mail.com",
    "mail.ru",
    "me.com",
    "meta.ua",
    "naver.com",
    "neuf.fr",
    "o2.pl",
    "onet.pl",
    "online.de",
    "op.pl",
    "orange.fr",
    "outlook.com",
    "pm.me",
    "posteo.de",
    "proton.me",
    "protonmail.ch",
    "protonmail.com",
    "qq.com",
    "rambler.ru",
    "rediffmail.com",
    "rocketmail.com",
    "rogers.com",
    "sapo.pt",
    "sbcglobal.net",
    "seznam.cz",
    "sfr.fr",
    "shaw.ca",
    "sina.com",
    "sky.com",
    "sohu.com",
    "t-online.de",
    "talktalk.net",
    "telenet.be",
    "terra.com.br",
    "tiscali.it",
    "tuta.com",
    "tuta.io",
    "tutanota.com",
    "tutanota.de",
    "ukr.net",
    "uol.com.br",
    "verizon.net",
    "virgilio.it",
    "virginmedia.com",
    "walla.co.il",
    "wanadoo.fr",
    "web.de",
    "wp.pl",
    "ya.ru",
    "yeah.net",
    "ymail.com",
    "zohomail.com",
];

/// Suffixes of two labels, by country code: names are registered under `co.uk`, not as `co.uk`.
const SECOND_LEVEL: &[(&str, &[&str])] = &[
    ("ae", &["ac", "co", "gov", "mil", "net", "org", "sch"]),
    (
        "ar",
        &["com", "edu", "gob", "gov", "int", "net", "org", "tur"],
    ),
    ("at", &["ac", "co", "gv", "or"]),
    ("au", &["asn", "com", "edu", "gov", "id", "net", "org"]),
    ("az", &["biz", "com", "edu", "gov", "info", "net", "org"]),
    ("bd", &["ac", "com", "edu", "gov", "net", "org"]),
    ("bh", &["com", "edu", "gov", "net", "org"]),
    ("bo", &["com", "edu", "gob", "net", "org"]),
    (
        "br",
        &[
            "adv", "art", "blog", "com", "eco", "edu", "emp", "eng", "gov", "ind", "inf", "jus",
            "med", "net", "org", "pro", "srv", "tec", "tv",
        ],
    ),
    ("by", &["com", "gov", "net", "org"]),
    ("cn", &["ac", "com", "edu", "gov", "net", "org"]),
    ("co", &["com", "edu", "gov", "net", "nom", "org"]),
    ("cr", &["ac", "co", "ed", "fi", "go", "or"]),
    ("cy", &["ac", "com", "gov", "ltd", "net", "org"]),
    ("do", &["com", "edu", "gob", "gov", "net", "org"]),
    (
        "ec",
        &["com", "edu", "fin", "gob", "gov", "info", "net", "org"],
    ),
    ("eg", &["com", "edu", "gov", "net", "org"]),
    ("es", &["com", "edu", "gob", "nom", "org"]),
    ("fr", &["asso", "com", "gouv", "nom", "prd", "tm"]),
    ("ge", &["com", "edu", "gov", "net", "org"]),
    ("gh", &["com", "edu", "gov", "org"]),
    ("gr", &["com", "edu", "gov", "net", "org"]),
    ("gt", &["com", "edu", "gob", "net", "org"]),
    ("hk", &["com", "edu", "gov", "idv", "net", "org"]),
    ("hn", &["com", "edu", "gob", "net", "org"]),
    ("hr", &["com", "from", "iz", "name"]),
    ("hu", &["co", "info", "org"]),
    (
        "id",
        &[
            "ac", "biz", "co", "desa", "go", "my", "net", "or", "sch", "web",
        ],
    ),
    ("il", &["ac", "co", "gov", "k12", "muni", "net", "org"]),
    (
        "in",
        &[
            "ac", "co", "edu", "firm", "gen", "gov", "ind", "net", "nic", "org", "res",
        ],
    ),
    ("jo", &["com", "edu", "gov", "net", "org"]),
    (
        "jp",
        &["ac", "ad", "co", "ed", "go", "gr", "lg", "ne", "or"],
    ),
    ("ke", &["ac", "co", "go", "info", "me", "ne", "or", "sc"]),
    ("kr", &["ac", "co", "go", "ne", "or", "pe", "re"]),
    ("kw", &["com", "edu", "gov", "net", "org"]),
    ("kz", &["com", "edu", "gov", "net", "org"]),
    ("lb", &["com", "edu", "gov", "net", "org"]),
    ("lk", &["ac", "com", "edu", "gov", "net", "org"]),
    ("ma", &["ac", "co", "gov", "net", "org", "press"]),
    ("mk", &["com", "edu", "gov", "inf", "name", "net", "org"]),
    ("mt", &["com", "edu", "net", "org"]),
    ("mx", &["com", "edu", "gob", "net", "org"]),
    ("my", &["com", "edu", "gov", "mil", "name", "net", "org"]),
    (
        "ng",
        &[
            "com", "edu", "gov", "i", "mobi", "name", "net", "org", "sch",
        ],
    ),
    ("ni", &["com", "edu", "gob", "net", "org"]),
    ("np", &["com", "edu", "gov", "net", "org"]),
    (
        "nz",
        &[
            "ac", "co", "geek", "gen", "govt", "iwi", "kiwi", "maori", "net", "org", "school",
        ],
    ),
    ("om", &["co", "com", "edu", "gov", "med", "net", "org"]),
    ("pa", &["com", "edu", "gob", "net", "org"]),
    ("pe", &["com", "edu", "gob", "net", "nom", "org"]),
    ("ph", &["com", "edu", "gov", "net", "org"]),
    ("pk", &["com", "edu", "gov", "net", "org"]),
    (
        "pl",
        &[
            "biz", "com", "edu", "gda", "gov", "info", "krakow", "net", "org", "waw", "wroclaw",
        ],
    ),
    ("pt", &["com", "edu", "gov", "net", "nome", "org"]),
    ("py", &["com", "edu", "gov", "net", "org"]),
    ("qa", &["com", "edu", "gov", "net", "org", "sch"]),
    ("ro", &["com", "info", "nom", "org", "store", "tm"]),
    ("rs", &["ac", "co", "edu", "gov", "in", "org"]),
    ("sa", &["com", "edu", "gov", "med", "net", "org", "sch"]),
    ("sg", &["com", "edu", "gov", "net", "org", "per"]),
    ("sv", &["com", "edu", "gob", "org"]),
    ("th", &["ac", "co", "go", "in", "mi", "net", "or"]),
    ("tn", &["com", "gov", "net", "org"]),
    (
        "tr",
        &[
            "av", "bel", "biz", "com", "dr", "edu", "gen", "gov", "info", "k12", "name", "net",
            "org", "tv", "web",
        ],
    ),
    (
        "tw",
        &["club", "com", "edu", "game", "gov", "idv", "net", "org"],
    ),
    ("tz", &["ac", "co", "go", "info", "me", "ne", "or", "sc"]),
    (
        "ua",
        &[
            "com", "dp", "edu", "gov", "if", "in", "kharkiv", "kharkov", "kh", "kiev", "kyiv",
            "lviv", "net", "od", "odesa", "odessa", "org", "pl", "te", "vn", "zp", "zt",
        ],
    ),
    ("ug", &["ac", "co", "com", "go", "ne", "or", "org", "sc"]),
    (
        "uk",
        &[
            "ac", "co", "gov", "ltd", "me", "net", "nhs", "org", "plc", "police", "sch",
        ],
    ),
    ("uy", &["com", "edu", "gub", "net", "org"]),
    ("uz", &["co", "com", "net", "org"]),
    (
        "ve",
        &["co", "com", "edu", "gob", "info", "net", "org", "web"],
    ),
    (
        "vn",
        &["ac", "biz", "com", "edu", "gov", "info", "net", "org"],
    ),
    (
        "za",
        &[
            "ac", "co", "edu", "gov", "law", "net", "nom", "org", "school", "web",
        ],
    ),
    ("zm", &["ac", "co", "com", "edu", "gov", "net", "org"]),
    ("zw", &["ac", "co", "gov", "org"]),
];

#[cfg(test)]
mod tests {
    use super::{FREE_MAIL, SECOND_LEVEL, company_of};

    fn key(email: &str) -> (String, bool) {
        let company = company_of(email).unwrap_or_else(|| panic!("{email} names a company"));
        (company.key, company.free_mail)
    }

    #[test]
    fn a_company_is_the_name_somebody_registered_whatever_the_mailbox() {
        for email in [
            "ana@acme.io",
            "Bo@ACME.io",
            "ci@eng.acme.io",
            "x@a.b.acme.io",
            "ana@acme.io.",
        ] {
            assert_eq!(key(email), ("acme.io".to_owned(), false), "{email}");
        }
        // The control: another name is another company.
        assert_eq!(key("ana@globex.io").0, "globex.io");
    }

    #[test]
    fn a_suffix_of_two_labels_is_not_a_company() {
        assert_eq!(key("ana@acme.co.uk").0, "acme.co.uk");
        assert_eq!(key("ana@mail.acme.co.uk").0, "acme.co.uk");
        assert_eq!(key("ana@acme.com.au").0, "acme.com.au");
        assert_eq!(key("ana@acme.com.br").0, "acme.com.br");
        assert_ne!(key("ana@acme.co.uk").0, key("bo@globex.co.uk").0);
        // `co` alone is a country here, and `acme.co` a name under it.
        assert_eq!(key("ana@eng.acme.co").0, "acme.co");
        assert_eq!(key("ana@acme.com.co").0, "acme.com.co");
    }

    #[test]
    fn a_free_mail_address_is_its_own_key() {
        for email in [
            "ana@gmail.com",
            "ana@yahoo.co.uk",
            "ana@hotmail.fr",
            "ana@outlook.com",
            "ana@gmx.de",
            "ana@proton.me",
            "ana@terra.com.br",
        ] {
            assert_eq!(key(email), (email.to_owned(), true), "{email}");
        }
        assert_eq!(key("Ana@Gmail.com").0, "ana@gmail.com");
        // The controls: a company that has one of those words in its name is a company.
        assert_eq!(
            key("ana@yahoo-consulting.com"),
            ("yahoo-consulting.com".to_owned(), false)
        );
        assert_eq!(key("ana@live.acme.io"), ("acme.io".to_owned(), false));
        assert_eq!(key("ana@live.studio"), ("live.studio".to_owned(), false));
    }

    #[test]
    fn an_address_without_a_domain_names_no_company() {
        for email in [
            "",
            "ana",
            "ana@",
            "@acme.io",
            "ana@localhost",
            "ana@acme..io",
        ] {
            assert_eq!(company_of(email), None, "{email}");
        }
    }

    #[test]
    fn the_lists_are_written_the_way_they_are_read() {
        for domain in FREE_MAIL {
            assert_eq!(*domain, domain.to_ascii_lowercase());
            assert!(domain.contains('.'), "{domain}");
        }
        for (country, labels) in SECOND_LEVEL {
            assert_eq!(country.len(), 2, "{country}");
            assert!(!labels.is_empty(), "{country}");
        }
    }
}
