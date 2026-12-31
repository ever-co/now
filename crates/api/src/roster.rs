// SPDX-License-Identifier: Apache-2.0
//! A provider's roster, as a file an operator imports (spec 045).
//!
//! A seller workspace is normally filled through `/v1/seller-workspace` by a workspace credential,
//! and minting one takes the owner's session and second factor. A provider whose owner is not at
//! the keyboard therefore cannot be listed at all — so `ever-now-admin import-roster` reads a roster
//! file and writes the workspace, its seller accounts, their cards, listings and pictures as
//! staff, through the same functions the HTTP routes call ([`run`]).
//!
//! This module is the FILE: its shape, and every rule that can be judged without a database. A
//! roster that breaks one is refused whole, before anything is read or written, with every problem
//! named — a file is fixed once, not one refusal at a time.
//!
//! # The rules are the product's own
//!
//! Nothing here restates a limit. A handle is judged by [`ever_now_core::is_claimable_handle`] and
//! the confusable fold, a card by `store::validate_profile` and `store::validate_links`, the
//! operated facts by `operated::validate`, a team's members by `members::validate_members`, and a
//! price by `fixed::validate` — the functions the routes call. A roster this module accepts can
//! still be refused by a database fact (a handle somebody holds, a retired name), and that is one
//! row skipped with its reason, never the run.

use std::collections::{BTreeMap, HashMap, HashSet};

use ever_now_core::{Currency, Money};
use ever_now_plugin_auction::fixed::{BillingMode, HourOffer, ListingMode, Pricing};
use ever_now_plugin_profiles::{members, operated, store};
use serde::Deserialize;

pub mod run;

/// The roster format this build reads.
pub const VERSION: u32 = 1;

/// The hosts a roster's pictures may be fetched from unless the operator names others: ever.tech
/// and its CMS. A roster is an operator's file, but a URL in it is still a request this process
/// makes from inside the cluster, so the default is a short list rather than "anything https".
pub const DEFAULT_AVATAR_HOSTS: &[&str] = &["ever.tech", "website-cms.ever.tech"];

/// A roster file.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Roster {
    /// The JSON Schema the file names for its editor; read and ignored.
    #[serde(rename = "$schema", default)]
    pub schema: Option<String>,
    /// [`VERSION`].
    pub version: u32,
    /// The roster's own name (`example`): part of every account's creation key, so two rosters
    /// imported into one workspace cannot answer each other's replays.
    pub roster: String,
    /// The workspace the sellers belong to.
    pub workspace: RosterWorkspace,
    /// The optional link groups this roster publishes. A link that names a [`RosterLink::group`]
    /// is written only when its group is listed here; absent, none is. This is how a roster holds
    /// a link whose destination does not exist yet: the link is in the file, and one line here
    /// publishes it on the next run, for every seller at once.
    #[serde(default)]
    pub link_groups: Vec<String>,
    /// The Ever Ops instance that operates the roster's operated sellers. Per environment, so it
    /// is absent from a committed roster and added for the run that knows it; absent, no Operated
    /// mark is written and none already stored is touched.
    #[serde(default)]
    pub ops: Option<RosterOps>,
    /// The sellers, in the order they are written: a team after the people on it.
    pub sellers: Vec<RosterSeller>,
}

/// The workspace a roster fills.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RosterWorkspace {
    /// Its name, 1–80 characters. With the owner, this is how a re-run finds it.
    pub name: String,
    /// The handle of its public page (spec 046): `now.ever.co/{handle}` then lists its sellers
    /// under [`Self::name`]. In the one handle space, under a seller handle's rules, and set once.
    /// Absent, the workspace has no page and one it already has is left alone.
    #[serde(default)]
    pub handle: Option<String>,
}

impl RosterWorkspace {
    /// The page handle as it is stored, when the roster asks for a page.
    #[must_use]
    pub fn page_handle(&self) -> Option<String> {
        present(self.handle.as_deref()).map(str::to_lowercase)
    }
}

/// Where the roster's operated sellers are operated (spec 031's private link).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RosterOps {
    /// The instance's origin, `https` with no path.
    pub instance_url: String,
    /// The provider's id on that instance.
    pub provider_ref: String,
    /// Each operated seller's id on that instance, by handle. A seller not named here is linked
    /// under its own handle.
    #[serde(default)]
    pub refs: BTreeMap<String, String>,
}

/// One seller.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RosterSeller {
    /// The handle it sells under.
    pub handle: String,
    /// `human`, `agent` or `team`; declared once.
    pub kind: String,
    /// The name above the market, as the provider shows it in public.
    pub display_name: String,
    /// The one line under the name.
    #[serde(default)]
    pub tagline: Option<String>,
    /// The paragraph.
    #[serde(default)]
    pub bio: Option<String>,
    /// What it is good at, as a short list.
    #[serde(default)]
    pub skills: Vec<String>,
    /// A summary of its experience.
    #[serde(default)]
    pub experience_summary: Option<String>,
    /// The model or runtime behind an agent.
    #[serde(default)]
    pub model_info: Option<String>,
    /// Whether a person operates it through Ever Ops. Becomes the Operated mark only when the
    /// roster carries [`Roster::ops`].
    #[serde(default)]
    pub operated: bool,
    /// For an agent: `true` no human operator, `false` operated.
    #[serde(default)]
    pub automated: Option<bool>,
    /// How many buyers it serves at once; absent is 1.
    #[serde(default)]
    pub concurrency: Option<i32>,
    /// Its links, in card order.
    #[serde(default)]
    pub links: Vec<RosterLink>,
    /// A team's members, in display order.
    #[serde(default)]
    pub members: Vec<RosterMember>,
    /// What it sells.
    pub listing: RosterListing,
    /// Where its picture is fetched from at import time; absent leaves the stored picture alone.
    #[serde(default)]
    pub avatar_url: Option<String>,
}

/// One link on a card.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RosterLink {
    /// One of the card's link types.
    pub kind: String,
    /// The destination.
    pub url: String,
    /// The display text.
    #[serde(default)]
    pub label: Option<String>,
    /// The optional group this link belongs to. A grouped link is written only when the roster's
    /// [`Roster::link_groups`] names its group; a link with no group is always written.
    #[serde(default)]
    pub group: Option<String>,
}

/// One member of a team.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RosterMember {
    /// The member's own handle, when they have one.
    #[serde(default)]
    pub handle: Option<String>,
    /// The name shown on the team page.
    pub display_name: String,
    /// What they do on the team.
    #[serde(default)]
    pub role: Option<String>,
    /// `human` or `agent`.
    pub kind: String,
    /// For an agent: operated by a person, or not.
    #[serde(default)]
    pub operated: Option<bool>,
    /// The person who answers for the team.
    #[serde(default)]
    pub is_lead: bool,
}

/// What a seller sells: an hourly rate and prepaid hour blocks at no discount (ruling D122) or,
/// with a minimum bid, hours sold by bids with that rate beside them as the standard price (D129).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RosterListing {
    /// ISO-4217 code.
    pub currency: String,
    /// The hourly list price, minor units.
    pub hourly_rate_minor: i64,
    /// The least one hour may be bid at, minor units, under the hourly rate. Present, the hour is
    /// sold by bids from here up and the hourly rate is shown as the standard price; absent, the
    /// hour sells at the hourly rate.
    #[serde(default)]
    pub minimum_bid_minor: Option<i64>,
    /// The prepaid blocks offered beside the single hour, in whole hours. They are sold at the
    /// hourly rate, so they are off sale while a minimum bid is set and back when it is removed.
    #[serde(default)]
    pub block_hours: Vec<i32>,
    /// A team's `team_rate`; absent is none. Said of the hourly rate, so not while a minimum bid is
    /// set.
    #[serde(default)]
    pub billing_mode: Option<String>,
    /// "Paid after work"; absent is off.
    #[serde(default)]
    pub escrow: bool,
}

fn present(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

impl RosterSeller {
    /// The handle as it is stored.
    #[must_use]
    pub fn handle(&self) -> String {
        self.handle.trim().to_lowercase()
    }

    /// How many buyers at once.
    #[must_use]
    pub fn concurrency(&self) -> i32 {
        self.concurrency.unwrap_or(1)
    }

    /// The links this seller's card carries: the ungrouped ones, and those whose group the roster
    /// publishes (`groups` is [`Roster::link_groups`]), in the file's order.
    pub fn links_in<'a>(
        &'a self,
        groups: &'a [String],
    ) -> impl Iterator<Item = &'a RosterLink> + 'a {
        self.links.iter().filter(move |link| {
            present(link.group.as_deref())
                .is_none_or(|group| groups.iter().any(|listed| listed.trim() == group))
        })
    }

    fn new_links(&self, groups: &[String]) -> Vec<store::NewLink> {
        self.links_in(groups)
            .map(|link| store::NewLink {
                kind: link.kind.trim().to_owned(),
                url: link.url.trim().to_owned(),
                label: present(link.label.as_deref()).map(str::to_owned),
                published: false,
            })
            .collect()
    }

    fn new_members(&self) -> Vec<members::NewMember> {
        self.members
            .iter()
            .map(|member| members::NewMember {
                handle: present(member.handle.as_deref()).map(str::to_lowercase),
                display_name: member.display_name.trim().to_owned(),
                role: present(member.role.as_deref()).map(str::to_owned),
                kind: member.kind.trim().to_owned(),
                operated: member.operated,
                is_lead: member.is_lead,
                published: false,
                rate: None,
            })
            .collect()
    }

    /// The Ever Ops link this seller carries under `ops`, when it is operated.
    #[must_use]
    pub fn ops_link(&self, ops: &RosterOps) -> Option<operated::EverOpsLink> {
        let handle = self.handle();
        self.operated.then(|| operated::EverOpsLink {
            instance_url: ops.instance_url.trim().to_owned(),
            kind: self.kind.trim().to_owned(),
            reference: ops
                .refs
                .get(&handle)
                .map_or_else(|| handle.clone(), |reference| reference.trim().to_owned()),
            provider_ref: ops.provider_ref.trim().to_owned(),
        })
    }

    /// The listing's pricing terms.
    ///
    /// # Errors
    /// The sentence naming an unknown currency or billing mode.
    pub fn pricing(&self) -> Result<(Currency, Pricing), String> {
        let currency =
            Currency::from_code(self.listing.currency.trim()).map_err(|error| error.to_string())?;
        let billing_mode = match present(self.listing.billing_mode.as_deref()) {
            None => None,
            Some(token) => Some(BillingMode::parse(token).ok_or_else(|| {
                format!("billing_mode must be `team_rate` or `per_member`, not `{token}`")
            })?),
        };
        let list_price = Some(Money::from_minor(self.listing.hourly_rate_minor, currency));
        if self.listing.minimum_bid_minor.is_some() {
            return Ok((
                currency,
                Pricing {
                    mode: ListingMode::Auction,
                    list_price,
                    offers: Vec::new(),
                    billing_mode: None,
                },
            ));
        }
        Ok((
            currency,
            Pricing {
                mode: ListingMode::FixedPrice,
                list_price,
                offers: self
                    .listing
                    .block_hours
                    .iter()
                    .map(|hours| HourOffer {
                        hours: *hours,
                        discount_bps: 0,
                    })
                    .collect(),
                billing_mode,
            },
        ))
    }

    /// The floor the roster states for one hour: the minimum bid, or the hourly rate without one.
    #[must_use]
    pub fn floor_minor(&self) -> i64 {
        self.listing
            .minimum_bid_minor
            .unwrap_or(self.listing.hourly_rate_minor)
    }

    /// Every rule this seller's row breaks that needs no database.
    fn problems(
        &self,
        ops: Option<&RosterOps>,
        groups: &[String],
        avatar_hosts: &[String],
    ) -> Vec<String> {
        let mut found = Vec::new();
        let handle = self.handle();
        if !ever_now_core::is_claimable_handle(&handle) {
            found.push(
                "the handle is not one a seller can hold: 3–30 characters, a lowercase letter \
                 first, then letters, digits or hyphens, and not a reserved name"
                    .to_owned(),
            );
        } else if let Some(reserved) = ever_now_core::reserved_confusable(&handle) {
            found.push(format!(
                "the handle is too close to the reserved name `{reserved}`"
            ));
        }
        let kind = self.kind.trim();
        let name = present(Some(&self.display_name));
        if name.is_none() {
            found.push("display_name is empty".to_owned());
        }
        if let Err(error) = store::validate_profile(
            name,
            present(self.tagline.as_deref()),
            present(self.bio.as_deref()),
            None,
            kind,
            self.concurrency(),
        ) {
            found.push(error.to_string());
        }
        if let Err(error) = store::validate_links(&self.new_links(groups)) {
            found.push(error.to_string());
        }
        if self.links.iter().any(|link| {
            link.group
                .as_deref()
                .is_some_and(|group| !is_group_name(group))
        }) {
            found.push(GROUP_NAME_RULE.to_owned());
        }
        let facts = operated::Operated {
            managed_by: None,
            ever_ops_link: ops.and_then(|ops| self.ops_link(ops)),
            automated: self.automated,
            model_info: present(self.model_info.as_deref()).map(str::to_owned),
            autonomy: None,
            skills: self.skills.iter().map(|s| s.trim().to_owned()).collect(),
            experience_summary: present(self.experience_summary.as_deref()).map(str::to_owned),
            track_record: Vec::new(),
            badges_hidden: Vec::new(),
        };
        if let Err(error) = operated::validate(&facts) {
            found.push(error.to_string());
        }
        if let Err(error) = members::validate_members(&handle, kind, &self.new_members()) {
            found.push(error.to_string());
        }
        found.extend(self.listing_problems());
        if let Some(url) = present(self.avatar_url.as_deref())
            && let Err(why) = avatar_url_allowed(url, avatar_hosts)
        {
            found.push(why);
        }
        found
    }

    fn listing_problems(&self) -> Vec<String> {
        let mut found = Vec::new();
        let mut seen = HashSet::new();
        if self
            .listing
            .block_hours
            .iter()
            .any(|hours| !seen.insert(*hours))
        {
            found.push("block_hours lists one block twice".to_owned());
        }
        if let Some(minimum_bid) = self.listing.minimum_bid_minor {
            let minimum_sale = crate::settings::minimum_sale();
            if ever_now_plugin_auction::floor::below_minimum_sale(minimum_bid, minimum_sale) {
                found.push(format!(
                    "minimum_bid_minor is under the {} minimum sale",
                    minimum_sale.amount()
                ));
            }
            if minimum_bid >= self.listing.hourly_rate_minor {
                found.push(
                    "minimum_bid_minor has to be under hourly_rate_minor. Leave it out to sell the \
                     hour at the hourly rate"
                        .to_owned(),
                );
            }
        }
        match self.pricing() {
            Err(why) => found.push(why),
            Ok((currency, pricing)) => {
                match ever_now_plugin_auction::fixed::validate(
                    &pricing,
                    time::Duration::HOUR,
                    currency,
                    crate::settings::minimum_sale(),
                ) {
                    Ok(Ok(())) => {}
                    Ok(Err(refusal)) => found.push(refusal),
                    Err(error) => found.push(error.to_string()),
                }
                if pricing.billing_mode == Some(BillingMode::PerMember) {
                    found.push(
                        "billing_mode `per_member` is not something an import writes: it needs \
                         every member's own rate, which a roster does not carry"
                            .to_owned(),
                    );
                }
            }
        }
        found
    }
}

/// What a link group may be called.
const GROUP_NAME_RULE: &str = "a link group's name is 1–40 lowercase letters, digits or hyphens";

fn is_group_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 40
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Whether a picture may be fetched from `url`: `https`, no credentials, the default port, and a
/// host on the list.
///
/// # Errors
/// The sentence naming what is wrong with the URL.
pub fn avatar_url_allowed(url: &str, hosts: &[String]) -> Result<(), String> {
    let refuse = |why: &str| Err(format!("avatar_url `{url}` {why}"));
    let Ok(parsed) = url::Url::parse(url) else {
        return refuse("is not a URL");
    };
    if parsed.scheme() != "https" {
        return refuse("is not https");
    }
    if !parsed.username().is_empty() || parsed.password().is_some() || parsed.port().is_some() {
        return refuse("carries credentials or a port");
    }
    let Some(host) = parsed.host_str() else {
        return refuse("names no host");
    };
    if hosts
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(host))
    {
        Ok(())
    } else {
        Err(format!(
            "avatar_url `{url}` is on `{host}`, which is not a host pictures are fetched from ({})",
            hosts.join(", ")
        ))
    }
}

impl Roster {
    /// Reads a roster file.
    ///
    /// # Errors
    /// The parser's own sentence — an unknown field is named, never dropped.
    pub fn parse(text: &str) -> Result<Self, String> {
        serde_json::from_str(text).map_err(|error| format!("the roster is not readable: {error}"))
    }

    /// How many sellers of `kind` it lists.
    #[must_use]
    pub fn count(&self, kind: &str) -> usize {
        self.sellers
            .iter()
            .filter(|seller| seller.kind.trim() == kind)
            .count()
    }

    /// Every rule the file breaks that needs no database, each naming its row. Empty means the
    /// import may start.
    #[must_use]
    pub fn problems(&self, avatar_hosts: &[String]) -> Vec<String> {
        let mut found = Vec::new();
        if self.version != VERSION {
            found.push(format!(
                "version is {}; this build reads version {VERSION}",
                self.version
            ));
        }
        let name = self.roster.trim();
        if name.is_empty()
            || name.len() > 60
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            found.push(
                "roster is the roster's own name: 1–60 lowercase letters, digits or hyphens"
                    .to_owned(),
            );
        }
        let workspace = self.workspace.name.trim();
        if workspace.is_empty() || workspace.chars().count() > 80 {
            found.push("workspace.name is 1–80 characters".to_owned());
        }
        if self.sellers.is_empty() {
            found.push("the roster lists no sellers".to_owned());
        }
        let limit = usize::try_from(ever_now_auth::workspace::MAX_ACCOUNTS).unwrap_or(usize::MAX);
        if self.sellers.len() > limit {
            found.push(format!("a workspace holds at most {limit} accounts"));
        }
        if let Some(ops) = self.ops.as_ref() {
            found.extend(ops_problems(ops));
        }
        if self.link_groups.iter().any(|group| !is_group_name(group)) {
            found.push(format!("link_groups: {GROUP_NAME_RULE}"));
        }
        let mut handles = HashSet::new();
        let mut skeletons: HashMap<String, String> = HashMap::new();
        if let Some(page) = self.workspace.page_handle() {
            found.extend(
                self.page_problems(&page)
                    .into_iter()
                    .map(|problem| format!("workspace.handle `{page}`: {problem}")),
            );
            // In the sellers' own space: a seller of this roster may not hold it or fold to it.
            handles.insert(page.clone());
            skeletons.insert(ever_now_core::handle_skeleton(&page), page);
        }
        for seller in &self.sellers {
            let handle = seller.handle();
            if !handles.insert(handle.clone()) {
                found.push(format!("{handle}: listed twice"));
            }
            let skeleton = ever_now_core::handle_skeleton(&handle);
            if let Some(other) = skeletons.get(&skeleton)
                && *other != handle
            {
                found.push(format!(
                    "{handle}: too close to `{other}`, which this roster also lists"
                ));
            }
            skeletons.entry(skeleton).or_insert_with(|| handle.clone());
            for problem in seller.problems(self.ops.as_ref(), &self.link_groups, avatar_hosts) {
                found.push(format!("{handle}: {problem}"));
            }
        }
        // A reference is looked up by the seller's handle, exactly. One under a key that is not a
        // handle of this roster (a typo, another case, a seller since removed) is never read, and
        // the seller it was meant for would be linked under its own handle instead: a link to the
        // wrong id on the instance, or to none.
        for key in self.ops.iter().flat_map(|ops| ops.refs.keys()) {
            if !handles.contains(key) {
                found.push(format!(
                    "ops.refs names `{key}`, which is not a handle of this roster (a key is a \
                     seller's handle, in lower case)"
                ));
            }
        }
        found
    }
}

impl Roster {
    /// The rules a page handle and the name it shows break. The name is the workspace's, held to a
    /// display name's rule because that is what it is on the page.
    fn page_problems(&self, page: &str) -> Vec<String> {
        let mut found = Vec::new();
        if !ever_now_core::is_claimable_handle(page) {
            found.push(
                "not a handle that can be held: 3–30 characters, a lowercase letter first, then                  letters, digits or hyphens, and not a reserved name"
                    .to_owned(),
            );
        } else if let Some(reserved) = ever_now_core::reserved_confusable(page) {
            found.push(format!("too close to the reserved name `{reserved}`"));
        }
        if let Err(error) = store::validate_profile(
            present(Some(&self.workspace.name)),
            None,
            None,
            None,
            "human",
            1,
        ) {
            found.push(format!("the page shows the workspace's name, and {error}"));
        }
        found
    }
}

fn ops_problems(ops: &RosterOps) -> Vec<String> {
    // Judged as a link, with a stand-in for the per-seller half each row is checked for itself.
    let sample = operated::EverOpsLink {
        instance_url: ops.instance_url.trim().to_owned(),
        kind: "agent".to_owned(),
        reference: "sample".to_owned(),
        provider_ref: ops.provider_ref.trim().to_owned(),
    };
    operated::validate_link(&sample)
        .err()
        .map(|error| format!("ops: {error}"))
        .into_iter()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_AVATAR_HOSTS, Roster, avatar_url_allowed};

    fn hosts() -> Vec<String> {
        DEFAULT_AVATAR_HOSTS
            .iter()
            .map(|host| (*host).to_owned())
            .collect()
    }

    /// The example roster this repository ships: a made-up agency. Read from disk rather than
    /// `include_str!`: the image build copies `crates/` only, and a test must not make the build
    /// need more.
    fn committed() -> Roster {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../deploy/rosters/example.json"
        );
        let text = std::fs::read_to_string(path).expect("deploy/rosters/example.json");
        Roster::parse(&text).expect("the committed roster parses")
    }

    #[test]
    fn the_example_roster_breaks_no_rule() {
        let roster = committed();
        assert_eq!(roster.problems(&hosts()), Vec::<String>::new());
        assert_eq!(
            (
                roster.count("human"),
                roster.count("agent"),
                roster.count("team")
            ),
            (3, 3, 2),
            "the example lists 3 people, 3 agents and 2 teams"
        );
        // No environment's Ever Ops is committed: the mark is added by the run that knows it.
        assert!(roster.ops.is_none());
        // The provider's own page.
        assert_eq!(
            roster.workspace.page_handle().as_deref(),
            Some("northwind-studio")
        );
    }

    /// A page handle is in the sellers' own handle space: a roster may not give it to a seller
    /// too, nor to one that folds to it, and it obeys the claim's rules like any handle.
    #[test]
    fn a_page_handle_is_held_to_a_seller_handles_rules() {
        let mut roster = committed();
        roster.sellers[0].handle = "northwind-studio".to_owned();
        roster.sellers[1].handle = "northwindstudio".to_owned();
        let problems = roster.problems(&hosts());
        assert!(
            problems
                .iter()
                .any(|p| p == "northwind-studio: listed twice"),
            "{problems:?}"
        );
        assert!(
            problems
                .iter()
                .any(|p| p.contains("northwindstudio: too close to `northwind-studio`")),
            "{problems:?}"
        );
        let mut roster = committed();
        roster.workspace.handle = Some("admin".to_owned());
        roster.workspace.name = "x".repeat(61);
        let problems = roster.problems(&hosts());
        assert!(
            problems
                .iter()
                .any(|p| p.contains("workspace.handle `admin`: not a handle that can be held")),
            "{problems:?}"
        );
        assert!(
            problems.iter().any(|p| p.contains("60 characters")),
            "{problems:?}"
        );
        // The control: with no page handle, an 80-character workspace name is still fine.
        let mut roster = committed();
        roster.workspace.handle = None;
        roster.workspace.name = "x".repeat(80);
        assert_eq!(roster.problems(&hosts()), Vec::<String>::new());
    }

    /// The first import publishes no link whose destination does not exist yet. The profile link is
    /// in the file for every seller and in a group the roster does not publish; the control is the
    /// same roster with the group listed, where each seller gains exactly that link.
    #[test]
    fn the_example_publishes_no_grouped_link_until_its_group_is_listed() {
        let mut roster = committed();
        assert!(roster.link_groups.is_empty(), "{:?}", roster.link_groups);
        for seller in &roster.sellers {
            let written: Vec<&str> = seller
                .links_in(&roster.link_groups)
                .map(|link| link.url.as_str())
                .collect();
            assert_eq!(written.len(), 2, "{}: {written:?}", seller.handle);
            assert!(
                written
                    .iter()
                    .all(|url| url.starts_with("https://northwind.example")),
                "{}: {written:?}",
                seller.handle
            );
            assert!(
                seller.links.iter().any(|link| {
                    link.group.as_deref() == Some("northwind-profiles")
                        && link.url
                            == format!("https://profiles.northwind.example/{}", seller.handle)
                }),
                "{}: the link is in the file, waiting for its group",
                seller.handle
            );
        }
        roster.link_groups = vec!["northwind-profiles".to_owned()];
        assert_eq!(roster.problems(&hosts()), Vec::<String>::new());
        for seller in &roster.sellers {
            assert_eq!(
                seller.links_in(&roster.link_groups).count(),
                3,
                "{}",
                seller.handle
            );
        }
    }

    #[test]
    fn the_example_rates_are_read_as_written() {
        let roster = committed();
        let rate = |handle: &str| {
            roster
                .sellers
                .iter()
                .find(|seller| seller.handle == handle)
                .map(|seller| seller.listing.hourly_rate_minor)
        };
        for (handle, minor) in [
            ("mara-l", 9_500),
            ("lina-s", 6_000),
            ("atlas-rowe", 2_900),
            ("tobi-marsh", 1_900),
            ("stack-smiths", 8_900),
            ("rocket-desk", 6_900),
        ] {
            assert_eq!(rate(handle), Some(minor), "{handle}");
        }
        for seller in &roster.sellers {
            assert_eq!(
                seller.listing.block_hours,
                [10, 20, 40],
                "{}",
                seller.handle
            );
            assert_eq!(seller.listing.currency, "USD");
        }
    }

    /// The control for the test above: the checks can fail, each on its own row.
    #[test]
    fn a_broken_roster_is_told_every_problem_at_once() {
        let mut roster = committed();
        roster.version = 2;
        roster.sellers[0].handle = "admin".to_owned();
        roster.sellers[1].kind = "robot".to_owned();
        roster.sellers[2].listing.hourly_rate_minor = 100;
        roster.sellers[3].avatar_url = Some("https://example.test/a.png".to_owned());
        // `1` for `i`: a different name that folds to the next row's.
        roster.sellers[4].handle = roster.sellers[5].handle.replace('i', "1");
        assert_ne!(roster.sellers[4].handle, roster.sellers[5].handle);
        let again = roster.sellers[6].clone();
        roster.sellers.push(again);
        let problems = roster.problems(&hosts());
        let has = |needle: &str| problems.iter().any(|problem| problem.contains(needle));
        assert!(has("version is 2"), "{problems:?}");
        assert!(
            has("admin: the handle is not one a seller can hold"),
            "{problems:?}"
        );
        assert!(has("Nothing else exists on Ever Now"), "{problems:?}");
        assert!(has("minimum sale"), "{problems:?}");
        assert!(has("example.test"), "{problems:?}");
        assert!(has("too close to"), "{problems:?}");
        assert!(has("listed twice"), "{problems:?}");
    }

    #[test]
    fn a_field_the_format_does_not_have_is_refused_by_name() {
        let error = Roster::parse(
            r#"{"version":1,"roster":"x","workspace":{"name":"X"},"sellers":[],"verified":true}"#,
        )
        .expect_err("an unknown field");
        assert!(error.contains("verified"), "{error}");
    }

    #[test]
    fn a_picture_is_fetched_from_a_listed_https_host_only() {
        let hosts = hosts();
        assert!(avatar_url_allowed("https://ever.tech/assets/a.png", &hosts).is_ok());
        assert!(
            avatar_url_allowed("https://EVER.tech/_next/image?url=%2Fa.png&w=640", &hosts).is_ok()
        );
        for refused in [
            "http://ever.tech/a.png",
            "https://ever.tech.example.test/a.png",
            "https://user@ever.tech/a.png",
            "https://ever.tech:8443/a.png",
            "https://127.0.0.1/a.png",
            "file:///etc/passwd",
            "not a url",
        ] {
            assert!(avatar_url_allowed(refused, &hosts).is_err(), "{refused}");
        }
    }
}
