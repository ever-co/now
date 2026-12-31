// SPDX-License-Identifier: Apache-2.0
//! Connect Express onboarding and standing (D77) — the seller's side of the money.
//!
//! D2: Ever Now holds no stored value. A seller's money lives at the rail, in an account **they** own
//! and Ever Now merely transfers into; this module is how that account comes to exist and how its
//! state is read back. No bank detail ever reaches Ever Now — the rail collects them on its own
//! hosted onboarding page, which is the entire point of Express.
//!
//! # Two writers, one truth
//!
//! The payee's standing is written by the `account.updated` notification (the primary path) and
//! re-read here when the stored copy is stale. The re-read is the honest fallback for a seller who
//! comes back from onboarding before the notification lands — never the only path, because a
//! surface that only ever learned standing by polling would show "restricted" for as long as
//! nobody looked.
//!
//! # The position is created once
//!
//! An Account Link expires in minutes and is single-use, so "Set up payouts" is clicked many
//! times. Each click mints a new link; the underlying account is created on the first click only,
//! guarded by both the stored row and a per-request idempotency key at the rail — a seller with
//! two receiving positions is a seller whose money can land somewhere they are not looking.
//!
//! # Why the key covers the request and not just the account
//!
//! A key of `payee:{entity}:{account}` — the account, and nothing about what is being asked for
//! it — identifies the *seller* rather than the *request*, and the difference is not academic:
//!
//! 1. A seller clicks "Set up payouts". The rail refuses: *"You can only create new accounts if
//!    you've signed up for Connect"* — a refusal about the platform's own account, nothing to do
//!    with this seller.
//! 2. Stripe saves the response for an idempotency key **whether it succeeded or failed**, for 24
//!    hours. The key is now spent, holding a refusal.
//! 3. The seller tries again with a different country. Same key, different parameters, so the rail
//!    answers *"Keys for idempotent requests can only be used with the same parameters"* — an
//!    error about our bookkeeping, shown to a seller who has done nothing wrong, for 24 hours.
//!
//! So the key is derived from the request's significant parameters — **every** value that reaches
//! the rail's create-account call and can differ between two clicks: the entity, the account, the
//! country, the kind of position, the contact address (Stripe's `email`) and the profile URL
//! (Stripe's `business_profile.url`). Change any of them and it is a different request, which gets
//! a different key. Change none of them and it is the same request, which still dedupes:
//! [`payee_idempotency_key`] is a pure function of its inputs, so the replay safety an
//! account-only key would buy is kept.
//!
//! The last two are in the list because the country is not the only thing a seller corrects.
//! `email` and `business_profile.url` are sent on the same call, so a key covering only the
//! country leaves the seller who fixes a typo in their address — or renames their handle, which
//! *is* the profile URL — holding the identical poisoned key. That is the same day of "keys for
//! idempotent requests can only be used with the same parameters", reached by a different click,
//! and `a_corrected_email_after_a_refusal_is_a_new_key` is red without them.
//!
//! ## The residual, stated plainly
//!
//! An **identical** retry after a refusal still replays that refusal until the rail's key expires.
//! That is correct behaviour and not a bug to route around: the client cannot know whether the
//! refused attempt created something, and minting a fresh key to "get past" a refusal is exactly
//! how a seller ends up with two receiving positions. What the request-scoped key removes is the
//! far larger failure — a refusal that also poisons every *different* request the seller could
//! make.
//!
//! And the cost of widening, stated with it: a key that separates more requests dedupes fewer of
//! them. A seller who changes their country, address or handle in the narrow window where the rail
//! created an account but the row recording it was never written gets a SECOND account, because
//! both sides now agree that is a second request. The stored row is the first guard and closes
//! that window in every ordinary case; the key is the second, and it is only reached when the
//! first was lost. Not widening costs the opposite — a day of an error message for a seller who
//! did nothing wrong — and that one happens on an ordinary click rather than in a crash window.

use ever_now_core::{EverNowError, PlatformEntity, Rail, Result};
use ever_now_payments_api::{IdempotencyKey, OnboardPayee, RailError, ReturnTo};
use sha2::{Digest as _, Sha256};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use tracing::warn;

use crate::CheckoutDeps;
use crate::backend::PayeeRecord;

/// The kind of receiving position Ever Now asks the rail to create.
///
/// A constant today, and still an input to [`payee_idempotency_key`] rather than a hard-coded
/// string inside it. The day a second kind exists, the key changes with it automatically — which
/// is the property that matters.
pub const PAYEE_KIND: &str = "express";

/// How many hex characters of the request digest go into the key.
///
/// Sixteen — 64 bits. The digest distinguishes requests from ONE account under ONE entity, so the
/// space it has to separate is a handful of countries, not an adversary's search. Long enough that
/// an accidental collision is not a thing that happens; short enough that the key stays readable
/// and well inside the rail's length limit.
const DIGEST_CHARS: usize = 16;

/// The idempotency key for creating one payee's receiving position.
///
/// The entity and account stay in the clear so an operator reading a rail's logs can tell whose
/// key this is; the digest covers **every** significant parameter, including those two again, so
/// the readable prefix is a label rather than the thing being relied on.
///
/// # Why the digest input is length-prefixed
///
/// Joining the parts with a separator would mean `entity="a:b", country="c"` and `entity="a",
/// country="b:c"` hash to the same bytes. Neither shape can occur today — both are validated
/// slugs — but a canonical encoding that is only unambiguous by accident is one validation change
/// away from two different requests sharing a key, and *that* failure creates a second receiving
/// position rather than an error message.
///
/// `country` is folded to upper case because the rail is given the upper-cased form; deriving the
/// key from the raw argument would give `us` and `US` two keys for one request, and the second
/// would create a second account.
///
/// `contact` and `profile_url` are the request's other two changeable parameters — Stripe's
/// `email` and `business_profile.url`. They are hashed exactly as they are sent, with no
/// normalising: whatever transformation the composition root applies on the way to the rail is
/// the same transformation applied on the way in here, because the argument IS the value the rail
/// is given. A key that normalised more than the request does would let two different requests
/// share it.
#[must_use]
pub fn payee_idempotency_key(
    rail: &Rail,
    entity: &PlatformEntity,
    account_id: &str,
    country: &str,
    contact: &str,
    profile_url: &str,
    kind: &str,
) -> IdempotencyKey {
    let country = country.to_ascii_uppercase();
    let mut hasher = Sha256::new();
    for part in [
        entity.as_str(),
        account_id,
        country.as_str(),
        contact,
        profile_url,
        kind,
    ] {
        // Length-prefixed: the length is unambiguous whatever the part contains.
        hasher.update(part.len().to_be_bytes());
        hasher.update(part.as_bytes());
    }
    let digest = format!("{:x}", hasher.finalize());
    let digest = digest.get(..DIGEST_CHARS).unwrap_or(digest.as_str());
    IdempotencyKey::scoped(rail, &format!("payee:{entity}:{account_id}:{digest}"))
}

/// How stale a stored standing may be before a read is re-read at the rail.
///
/// Short, because the one moment it matters is a seller returning from the rail's onboarding page
/// expecting to see the result; long enough that a page refreshed repeatedly does not become a
/// stream of API calls.
pub const STANDING_FRESH_FOR: Duration = Duration::minutes(1);

/// How long a page waits for the rail to say how a payee stands. After it the page shows the stored
/// standing: the rails set no deadline of their own.
pub const STANDING_ANSWER_WITHIN: std::time::Duration = std::time::Duration::from_secs(3);

/// Where a payee stands, in the words a page renders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PayoutState {
    /// No receiving position yet.
    None,
    /// A position exists; the rail still wants something.
    Onboarding,
    /// Onboarding is done but the rail will not pay out yet.
    Restricted,
    /// The rail would pay out.
    Enabled,
}

impl PayoutState {
    /// The stored token.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Onboarding => "onboarding",
            Self::Restricted => "restricted",
            Self::Enabled => "enabled",
        }
    }

    fn of(record: &PayeeRecord) -> Self {
        if record.can_receive {
            Self::Enabled
        } else if record.onboarding_complete {
            // The rail took everything it asked for and still will not pay out. That is a
            // different sentence to the seller than "you have not finished yet", and rendering
            // them the same is how somebody waits for a step that does not exist.
            Self::Restricted
        } else {
            Self::Onboarding
        }
    }
}

/// A payee's standing, as a page reads it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct PayoutStanding {
    /// Where they stand.
    pub state: PayoutState,
    /// Whether the rail would pay out.
    pub can_receive: bool,
    /// Whether the rail has everything it asked for.
    pub onboarding_complete: bool,
    /// Why payouts are blocked, when they are. Opaque text from the rail.
    pub blocked_reason: Option<String>,
    /// What the rail still wants. Opaque identifiers.
    pub outstanding: Vec<String>,
}

impl PayoutStanding {
    /// The standing of an account with no receiving position.
    #[must_use]
    pub fn none() -> Self {
        Self {
            state: PayoutState::None,
            can_receive: false,
            onboarding_complete: false,
            blocked_reason: None,
            outstanding: Vec::new(),
        }
    }

    fn of(record: &PayeeRecord) -> Self {
        Self {
            state: PayoutState::of(record),
            can_receive: record.can_receive,
            onboarding_complete: record.onboarding_complete,
            blocked_reason: record.blocked_reason.clone(),
            outstanding: record.outstanding.clone(),
        }
    }
}

/// The phrase every rail's refusal of a country carries (`payments-stripe`, `payments-fake`):
/// how [`onboard_at`] tells that refusal, which is the seller's to read and act on, from every
/// other one, which is not.
pub const OUTSIDE_PAYOUT_REGIONS: &str = "outside the payout regions";

/// Why onboarding could not start.
///
/// The text in `RailUnavailable` and `RailRefused` is the rail's own, written for an operator: it
/// can carry the provider's wording and, when the rail created an account before it failed, that
/// account's id. It is for a staff command's output and the server's log. A route a seller calls
/// answers with [`OnboardRefusal::for_the_seller`] instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OnboardRefusal {
    /// The country is outside this entity's payout regions (D72 §2.3). The sentence is the
    /// seller's: it names the country they chose and nothing of the provider's.
    UnsupportedCountry(String),
    /// The rail gave no usable answer (unreachable, or an answer that could not be read);
    /// retrying is safe.
    RailUnavailable(String),
    /// The rail refused.
    RailRefused(String),
}

impl OnboardRefusal {
    /// What a seller is told. A country's refusal is theirs to act on and is given whole; the
    /// other two say what happened in this product's words and name nothing of the provider's —
    /// no account id, no provider sentence.
    #[must_use]
    pub fn for_the_seller(&self) -> String {
        match self {
            Self::UnsupportedCountry(why) => why.clone(),
            Self::RailUnavailable(_) => "payouts could not be set up just now: the payment \
                                         provider gave no answer. Nothing was saved, and trying \
                                         again is safe"
                .to_owned(),
            Self::RailRefused(_) => "payouts could not be set up: the payment provider refused \
                                     the request. Nothing was saved. If this keeps happening, \
                                     tell us"
                .to_owned(),
        }
    }

    /// The rail's own account of it, for the server's log and for staff.
    #[must_use]
    pub fn for_staff(&self) -> &str {
        match self {
            Self::UnsupportedCountry(why) | Self::RailUnavailable(why) | Self::RailRefused(why) => {
                why
            }
        }
    }
}

/// Reads a payee's standing, re-reading it at the rail when the stored copy is stale.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure. A rail that will not answer is NOT an error: the
/// stored standing is returned and the failure is logged, because a seller's page showing a
/// truth a little out of date beats a seller's page showing an error.
pub async fn standing(
    pool: &PgPool,
    deps: &CheckoutDeps,
    account_id: &str,
    now: OffsetDateTime,
) -> Result<PayoutStanding> {
    let mut conn = pool.acquire().await.map_err(upstream)?;
    let entity = &deps.scope.platform_entity;
    let Some(record) = deps.backend.payee(&mut conn, entity, account_id).await? else {
        return Ok(PayoutStanding::none());
    };
    let fresh = record
        .last_read_at
        .is_some_and(|at| now - at < STANDING_FRESH_FOR);
    if record.can_receive || fresh {
        return Ok(PayoutStanding::of(&record));
    }
    // Stale and not yet enabled: ask the rail. This is the path a seller returning from
    // onboarding takes, before `account.updated` has arrived. The connection goes back to the pool
    // first: a slow rail must not hold one that every other page needs.
    drop(conn);
    let rail = deps.backend.rail();
    let asked = rail.payee_standing(entity, &record.position);
    let Ok(answer) = tokio::time::timeout(STANDING_ANSWER_WITHIN, asked).await else {
        warn!(
            account = account_id,
            "payee standing not answered in time; serving the stored copy"
        );
        return Ok(PayoutStanding::of(&record));
    };
    match answer {
        Ok(read) => {
            let mut conn = pool.acquire().await.map_err(upstream)?;
            deps.backend
                .update_payee(&mut conn, entity, &read, now)
                .await?;
            Ok(PayoutStanding {
                state: if read.can_receive {
                    PayoutState::Enabled
                } else if read.onboarding_complete {
                    PayoutState::Restricted
                } else {
                    PayoutState::Onboarding
                },
                can_receive: read.can_receive,
                onboarding_complete: read.onboarding_complete,
                blocked_reason: read.blocked_reason,
                outstanding: read.outstanding,
            })
        }
        Err(error) => {
            warn!(account = account_id, %error, "payee standing not re-read; serving the stored copy");
            Ok(PayoutStanding::of(&record))
        }
    }
}

/// The page an onboarding was started on, and so the one the rail sends the person back to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartedFrom<'a> {
    /// A seller's own payouts page.
    Payouts,
    /// The page of the workspace with this id. Its owner may hold no handle, and the payouts page
    /// has nothing to show such a person.
    Workspace(&'a str),
}

impl StartedFrom<'_> {
    fn return_to(self, web_url: &str) -> ReturnTo {
        let (page, separator) = match self {
            Self::Payouts => (format!("{web_url}/dashboard/payouts"), '?'),
            Self::Workspace(id) => (format!("{web_url}/dashboard/workspace?w={id}"), '&'),
        };
        ReturnTo {
            success: format!("{page}{separator}return=1"),
            cancel: format!("{page}{separator}refresh=1"),
        }
    }
}

/// Starts (or resumes) Express onboarding, returning the link the payee follows.
///
/// The position is created on the first call and reused thereafter; only the link is new each
/// time. The rail call happens with **no transaction open** — it is a network call, and holding a
/// row lock across somebody else's outage is how one slow dependency becomes a database incident.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn onboard(
    pool: &PgPool,
    deps: &CheckoutDeps,
    account_id: &str,
    handle: &str,
    contact: &str,
    country: &str,
) -> Result<std::result::Result<(String, OffsetDateTime), OnboardRefusal>> {
    // Built once and handed to BOTH the request and the key, so the two cannot drift: a key
    // derived from a differently-spelled profile URL than the one sent is a key that stops
    // matching the request it is supposed to identify.
    let profile_url = ever_now_core::profile_url(&deps.web_url, handle);
    let from = StartedFrom::Payouts;
    onboard_at(pool, deps, account_id, &profile_url, contact, country, from).await
}

/// [`onboard`] for a payee whose public page is not a seller's own — a workspace's own payee
/// (spec 034 FR-027), onboarded by its owner, who may hold no handle at all. The KYC record is
/// the owner's account's, exactly as for a personal seller, so an owner who already onboarded
/// for their own sales resumes that same position rather than creating a second one.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn onboard_at(
    pool: &PgPool,
    deps: &CheckoutDeps,
    account_id: &str,
    profile_url: &str,
    contact: &str,
    country: &str,
    from: StartedFrom<'_>,
) -> Result<std::result::Result<(String, OffsetDateTime), OnboardRefusal>> {
    let entity = deps.scope.platform_entity.clone();
    let existing = {
        let mut conn = pool.acquire().await.map_err(upstream)?;
        deps.backend.payee(&mut conn, &entity, account_id).await?
    };
    let account = account_id
        .parse::<ever_now_core::AccountId>()
        .map_err(|_| EverNowError::invalid("the account id is not a ULID"))?;
    let profile_url = profile_url.to_owned();
    let link = deps
        .backend
        .rail()
        .onboard_payee(OnboardPayee {
            entity: entity.clone(),
            account,
            contact: contact.to_owned(),
            profile_url: profile_url.clone(),
            country: country.to_ascii_uppercase(),
            position: existing.as_ref().map(|record| record.position.clone()),
            return_to: from.return_to(&deps.web_url),
            // Per REQUEST, never per click: the link is disposable, the account is not, and a
            // seller who corrects their country — or their address, or their handle — is making a
            // different request rather than repeating the last one. See the module note on the
            // refusal an account-only key would cache.
            idempotency_key: payee_idempotency_key(
                &deps.scope.rail,
                &entity,
                account_id,
                country,
                contact,
                &profile_url,
                PAYEE_KIND,
            ),
        })
        .await;
    let link = match link {
        Ok(link) => link,
        Err(error) => return Ok(Err(refusal_of(error))),
    };
    if existing.is_none() {
        let mut conn = pool.acquire().await.map_err(upstream)?;
        // First writer wins: if two clicks raced, the row already there is the one that counts,
        // and two clicks that changed nothing got the same position anyway, because the same
        // request derives the same key.
        deps.backend
            .remember_payee(&mut conn, &entity, account_id, &link.position)
            .await?;
    }
    Ok(Ok((link.url, link.expires_at)))
}

/// Which refusal a rail's error is.
///
/// A country's refusal is told by the rails' own whole phrase, [`OUTSIDE_PAYOUT_REGIONS`], which
/// they answer with before they call anybody. No other refusal is taken for it, whatever it
/// mentions: a provider's sentence about payouts, sent after an account was created, is a refusal
/// of the onboarding and is staff's to read.
fn refusal_of(error: RailError) -> OnboardRefusal {
    match error {
        RailError::Retryable { message } => OnboardRefusal::RailUnavailable(message),
        RailError::Permanent { message } if message.contains(OUTSIDE_PAYOUT_REGIONS) => {
            OnboardRefusal::UnsupportedCountry(message)
        }
        other => OnboardRefusal::RailRefused(other.to_string()),
    }
}

fn upstream(error: impl core::fmt::Display) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        OUTSIDE_PAYOUT_REGIONS, OnboardRefusal, PAYEE_KIND, StartedFrom, payee_idempotency_key,
        refusal_of,
    };
    use ever_now_payments_api::RailError;

    /// The rail sends a person back to the page they left. A workspace's owner sent to the seller's
    /// payouts page is told to claim a handle, right after setting payouts up.
    #[test]
    fn the_rail_returns_a_person_to_the_page_they_started_on() {
        let site = "https://now.ever.example";
        let own = StartedFrom::Payouts.return_to(site);
        assert_eq!(
            own.success,
            "https://now.ever.example/dashboard/payouts?return=1"
        );
        assert_eq!(
            own.cancel,
            "https://now.ever.example/dashboard/payouts?refresh=1"
        );
        let workspace = StartedFrom::Workspace("01JWORKSPACE").return_to(site);
        assert_eq!(
            workspace.success,
            "https://now.ever.example/dashboard/workspace?w=01JWORKSPACE&return=1"
        );
        assert_eq!(
            workspace.cancel,
            "https://now.ever.example/dashboard/workspace?w=01JWORKSPACE&refresh=1"
        );
    }

    /// A country's refusal is the rails' own phrase and nothing else is taken for one.
    #[test]
    fn only_the_rails_own_phrase_is_a_countrys_refusal() {
        // The two rails' sentences, as they write them.
        for theirs in [
            "`ZZ` is outside the payout regions entity `ever-technologies-ltd` can pay sellers out in (D72 §2.3); a payout that cannot be made must not be promised",
            "country `ZZ` is outside the payout regions this rail serves",
        ] {
            assert!(
                matches!(
                    refusal_of(RailError::Permanent {
                        message: theirs.to_owned()
                    }),
                    OnboardRefusal::UnsupportedCountry(_)
                ),
                "{theirs}"
            );
        }
        // A provider's sentence that mentions payouts, after an account was created: a refusal
        // of the onboarding, and never a sentence for the seller.
        let late = "create account link: payouts are not enabled for this platform; the Express account `acct_1AbCdEf` was created at Stripe by this call and is recorded nowhere here";
        let refused = refusal_of(RailError::Permanent {
            message: late.to_owned(),
        });
        assert!(
            matches!(refused, OnboardRefusal::RailRefused(_)),
            "{refused:?}"
        );
        assert!(!refused.for_the_seller().contains("acct_"));
        // No usable answer stays what it is, payouts or not.
        assert!(matches!(
            refusal_of(RailError::Retryable {
                message: "payouts: request timed out".to_owned()
            }),
            OnboardRefusal::RailUnavailable(_)
        ));
    }

    /// A seller is told what happened and nothing of the provider's: the rail's own text can
    /// name the account it created and quote the provider, and that text is staff's.
    #[test]
    fn a_seller_is_never_shown_the_rails_own_account_of_a_refusal() {
        let rails = "create account link: account_invalid; the Express account `acct_1AbCdEf` was \
                     created at Stripe by this call and is recorded nowhere here";
        for refusal in [
            OnboardRefusal::RailRefused(rails.to_owned()),
            OnboardRefusal::RailUnavailable(rails.to_owned()),
        ] {
            let told = refusal.for_the_seller();
            assert!(told.starts_with("payouts could not be set up"), "{told}");
            assert!(told.contains("Nothing was saved"), "{told}");
            for theirs in [
                "acct_",
                "Stripe",
                "Express",
                "account_invalid",
                "account link",
            ] {
                assert!(!told.contains(theirs), "`{theirs}` in: {told}");
            }
            // Staff still get all of it.
            assert_eq!(refusal.for_staff(), rails);
        }
        // The two are told apart: one is worth trying again, the other is not.
        assert!(
            OnboardRefusal::RailUnavailable(String::new())
                .for_the_seller()
                .contains("trying again is safe")
        );
        assert!(
            !OnboardRefusal::RailRefused(String::new())
                .for_the_seller()
                .contains("trying again")
        );
        // A country's refusal is the seller's to act on, and is theirs whole.
        let country = format!("`ZZ` is {OUTSIDE_PAYOUT_REGIONS} this rail serves");
        assert_eq!(
            OnboardRefusal::UnsupportedCountry(country.clone()).for_the_seller(),
            country
        );
    }
    use ever_now_core::{PlatformEntity, Rail};

    fn rail() -> Rail {
        Rail::new("stripe").expect("a static rail key")
    }

    fn entity(key: &str) -> PlatformEntity {
        PlatformEntity::new(key).expect("a static entity key")
    }

    /// What the composition root sends for this seller when nothing about them has changed.
    const CONTACT: &str = "maya@example.test";
    const PROFILE: &str = "https://ever.test/maya";

    fn key(entity_key: &str, account: &str, country: &str, kind: &str) -> String {
        keyed(entity_key, account, country, CONTACT, PROFILE, kind)
    }

    fn keyed(
        entity_key: &str,
        account: &str,
        country: &str,
        contact: &str,
        profile_url: &str,
        kind: &str,
    ) -> String {
        payee_idempotency_key(
            &rail(),
            &entity(entity_key),
            account,
            country,
            contact,
            profile_url,
            kind,
        )
        .as_str()
        .to_owned()
    }

    const ACCOUNT: &str = "01J0000000000000000000000A";
    const OTHER: &str = "01J0000000000000000000000B";

    /// The same request derives the same key, every time.
    ///
    /// This is the property an account-only key has and the request-scoped key keeps: two clicks
    /// on "Set up
    /// payouts" from one seller who has changed nothing must still be one account at the rail.
    #[test]
    fn the_same_request_derives_the_same_key() {
        let first = key("ever-technologies-ltd", ACCOUNT, "US", PAYEE_KIND);
        let second = key("ever-technologies-ltd", ACCOUNT, "US", PAYEE_KIND);
        assert_eq!(first, second, "a pure function of the request");
        // Case is normalised, because the rail is handed the upper-cased country. Two keys for one
        // request would be two accounts for one seller.
        assert_eq!(
            key("ever-technologies-ltd", ACCOUNT, "us", PAYEE_KIND),
            first,
            "`us` and `US` are the same request"
        );
    }

    /// Every significant parameter moves the key.
    ///
    /// The country is the one the live defect turned on: a seller correcting it must get a NEW
    /// key rather than "keys for idempotent requests can only be used with the same parameters".
    ///
    /// # The control
    ///
    /// The unchanged request above is asserted equal in the test before this one. Without it,
    /// "the key changed" would also be satisfied by a key containing a random number — which
    /// would pass every assertion here and create a fresh account on every click.
    #[test]
    fn every_significant_parameter_moves_the_key() {
        let base = key("ever-technologies-ltd", ACCOUNT, "US", PAYEE_KIND);
        for (label, other) in [
            (
                "country",
                key("ever-technologies-ltd", ACCOUNT, "GB", PAYEE_KIND),
            ),
            (
                "account",
                key("ever-technologies-ltd", OTHER, "US", PAYEE_KIND),
            ),
            ("entity", key("ever-labs-oy", ACCOUNT, "US", PAYEE_KIND)),
            (
                "kind",
                key("ever-technologies-ltd", ACCOUNT, "US", "custom"),
            ),
            // Stripe's `email`, and Stripe's `business_profile.url`. Both are sent on the same
            // create-account call as the country, so both are parameters a replay can differ in —
            // and a key blind to them poisons a seller who fixes a typo in their address exactly
            // the way a key blind to the country poisons a seller who fixes their country.
            (
                "contact",
                keyed(
                    "ever-technologies-ltd",
                    ACCOUNT,
                    "US",
                    "maya@exmaple.test",
                    PROFILE,
                    PAYEE_KIND,
                ),
            ),
            (
                "profile url",
                keyed(
                    "ever-technologies-ltd",
                    ACCOUNT,
                    "US",
                    CONTACT,
                    "https://ever.test/maya-draft",
                    PAYEE_KIND,
                ),
            ),
        ] {
            assert_ne!(base, other, "a different {label} is a different request");
        }
    }

    /// The key stays inside what a rail will accept, and says whose it is.
    ///
    /// Stripe's limit is 255 characters. The readable prefix is what lets an operator match a key
    /// in a rail's logs to an account without reversing a digest.
    #[test]
    fn the_key_is_readable_and_within_the_rails_limit() {
        let key = key("ever-technologies-ltd", ACCOUNT, "US", PAYEE_KIND);
        assert!(
            key.starts_with("stripe:payee:ever-technologies-ltd:"),
            "{key}"
        );
        assert!(
            key.contains(ACCOUNT),
            "an operator can find the account: {key}"
        );
        assert!(key.len() < 255, "{} characters: {key}", key.len());
        // The digest is the tail, and it is not the whole hash — a key is a label, not a proof.
        assert_eq!(
            key.rsplit(':').next().map(str::len),
            Some(super::DIGEST_CHARS)
        );
    }

    /// Two different requests cannot collide by their parts running together.
    ///
    /// Length-prefixing is what makes this true. With a `:` join, an entity ending in a separator
    /// and a country beginning with one would hash identically — and a shared key between two
    /// different requests is the failure that creates a SECOND receiving position, which is worse
    /// than any error message.
    #[test]
    fn the_digest_input_is_unambiguous() {
        // The parts are validated slugs today, so this is asserted at the digest rather than
        // through the public constructors: what is being proven is that the ENCODING separates
        // them, not that the current validators happen to.
        let run_together = keyed(
            "ever-technologies-ltd",
            "01J0",
            "USGB",
            CONTACT,
            PROFILE,
            PAYEE_KIND,
        );
        let split_differently = keyed(
            "ever-technologies-ltd",
            "01J0US",
            "GB",
            CONTACT,
            PROFILE,
            PAYEE_KIND,
        );
        assert_ne!(
            run_together, split_differently,
            "the same characters split differently are different requests"
        );
    }
}
