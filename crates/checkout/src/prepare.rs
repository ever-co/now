// SPDX-License-Identifier: Apache-2.0
//! `POST /v1/checkout/intents` — the one entry: quote the way the engine will, prepare the
//! payment at the rail, write the row.
//!
//! This is the one money entry that accepts no credential, by design: it is how accounts are
//! born (payment creates the account). D77's login-for-every-money-action is satisfied one step later —
//! the BOOKING always happens under an account the notification minted, never under a guest
//! string. Which is also why the entry is limited per address and per origin: an unlimited
//! anonymous payment-preparation endpoint is a card-testing surface.

use std::collections::BTreeMap;

use ever_now_core::{
    EverNowError, Money, RequestFingerprint, Result, check_replay, is_claimable_handle,
    reserved_confusable,
};
use ever_now_payments_api::{CaptureMode, IdempotencyKey, PrepareIntent, RailError};
use ever_now_plugin_activation::ActivationPolicy;
use ever_now_plugin_auction::engine::AuctionPolicy;
use ever_now_plugin_auction::fixed::Offer;
use ever_now_plugin_auction::service::SellerFacts;
use ever_now_plugin_ranks::{ClaimRequest, RankPolicy};
use ever_now_plugin_trials::store::Application;
use rand::TryRngCore as _;
use sqlx::{Acquire as _, PgPool};
use time::{Duration, OffsetDateTime};
use tracing::warn;

use crate::backend::PayerIdentity;
use crate::disclosures::{self, Disclosures};
use crate::quote::{self, Quote, QuoteRefusal};
use crate::store::{self, CheckoutRow, Kind, Lane, NewCheckout};
use crate::{CheckoutDeps, LEGAL_VERSIONS};

/// The field-set version of a checkout's fingerprint.
const FINGERPRINT_VERSION: u16 = 1;
/// How many checkouts one address may prepare inside [`RATE_WINDOW`].
pub const EMAIL_LIMIT: i64 = 5;
/// How many checkouts one origin may prepare inside [`RATE_WINDOW`].
pub const IP_LIMIT: i64 = 30;
/// The window the two limits count over.
pub const RATE_WINDOW: Duration = Duration::minutes(15);
/// How long a signed-out claim's pending intent holds the handle it wants (spec 007 US3's
/// soft-hold). A second, unrelated guest is refused the same handle for this long; after it, or
/// once the first intent leaves `pending`, the hold lapses. Named apart from [`RATE_WINDOW`]
/// though it shares the value — D97 §3's warning that two windows of the same number must not be
/// conflated in code or copy — because it guards a different thing (one handle, not one address).
pub const HANDLE_HOLD_WINDOW: Duration = Duration::minutes(15);

/// The versions the page says it displayed.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct Accept {
    /// Terms of Service version.
    pub tos: String,
    /// Privacy Policy version.
    pub privacy: String,
}

/// A checkout, as requested.
#[derive(Debug, Clone)]
pub struct PrepareRequest {
    /// What is being bought.
    pub kind: Kind,
    /// The bid's seller.
    pub seller: Option<String>,
    /// The claim's tag (canonical slug).
    pub tag: Option<String>,
    /// The claim's market.
    pub market: Option<String>,
    /// The claim's locale.
    pub locale: String,
    /// The handle a signed-out claim wants.
    pub handle: Option<String>,
    /// The bid / claim amount; ignored for activation.
    pub amount: Option<Money>,
    /// The address, when signed out.
    pub email: Option<String>,
    /// The session's account, when signed in.
    pub session: Option<ever_now_auth::Account>,
    /// The caller's key.
    pub idempotency_key: String,
    /// The versions displayed.
    pub accept: Accept,
    /// Where the request came from.
    pub client_ip: Option<String>,
    /// The opaque `ref` of a "buy more on Ever Now" link (spec 033 FR-009), as posted.
    pub engagement_ref: Option<String>,
    /// Where the buyer is offered the way back to after the checkout (spec 043 FR-004): the
    /// address a seller's own front asked for, ALREADY validated by the caller against the
    /// deployment's return origins. Only a purchase or a bid carries one.
    pub return_to: Option<String>,
}

/// The longest `ref` a checkout keeps (spec 033 FR-009).
pub const ENGAGEMENT_REF_MAX: usize = 64;

/// A checkout's `ref`, checked: absent or empty is none; otherwise 1–64 of `[A-Za-z0-9-]`, or a
/// sentence saying so. Opaque on purpose — nothing reads meaning into it — and plain on purpose:
/// it is copied into an event every endpoint keeps, so it may carry no markup, separator or space.
///
/// # Errors
/// The sentence the checkout is refused with.
pub fn engagement_ref(raw: Option<&str>) -> std::result::Result<Option<String>, String> {
    let Some(raw) = raw.filter(|raw| !raw.is_empty()) else {
        return Ok(None);
    };
    if raw.len() > ENGAGEMENT_REF_MAX
        || !raw
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err(format!(
            "ref is at most {ENGAGEMENT_REF_MAX} letters, digits and hyphens; this one is not"
        ));
    }
    Ok(Some(raw.to_owned()))
}

/// The longest return address a checkout keeps (spec 043 FR-004).
pub const RETURN_TO_MAX: usize = 1024;

/// A checkout's way back, as this crate re-checks it: absent or empty is none; otherwise the
/// checkout is a purchase or a bid, and the value is a bounded `https` address.
///
/// The rule that decides WHICH addresses are honoured — an origin exactly equal to one of the
/// deployment's return origins — is the caller's (`ever_now_api::handoff`), because the list is the
/// deployment's. This is the floor under it, and the column's own constraint is the floor under
/// this: a caller that forgot to validate still cannot store another scheme or a megabyte.
///
/// # Errors
/// The sentence the checkout is refused with, led by the `return_not_allowed` code.
pub fn return_to(kind: Kind, raw: Option<&str>) -> std::result::Result<Option<String>, String> {
    let Some(raw) = raw.filter(|raw| !raw.is_empty()) else {
        return Ok(None);
    };
    if !matches!(kind, Kind::Purchase | Kind::Bid) {
        return Err(
            "return_not_allowed: only a purchase or a bid on a seller carries a return address"
                .to_owned(),
        );
    }
    if raw.len() > RETURN_TO_MAX || raw.len() <= "https://".len() || !raw.starts_with("https://") {
        return Err(format!(
            "return_not_allowed: a return address is an https address of at most {RETURN_TO_MAX} \
             bytes"
        ));
    }
    Ok(Some(raw.to_owned()))
}

/// Frames what a hand-off link adds to a request — the `ref` and the return address — each only
/// when present, so a request without them keeps the fingerprint it had before either existed,
/// and its replay still matches. Present, each is part of what was asked for: the same key under
/// another `ref` or another return address is another request, refused like any other difference
/// rather than answered with the first one's preparation and the second value silently dropped
/// (spec 033 FR-009; spec 043 FR-004).
fn with_handoff(mut print: RequestFingerprint, request: &PrepareRequest) -> String {
    if let Some(reference) = request
        .engagement_ref
        .as_deref()
        .filter(|reference| !reference.is_empty())
    {
        print = print.field("ref").field(reference);
    }
    if let Some(back) = request.return_to.as_deref().filter(|back| !back.is_empty()) {
        print = print.field("return_to").field(back);
    }
    print.finish()
}

/// Why a checkout was not prepared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrepareRefusal {
    /// A malformed request (`422`).
    Invalid(String),
    /// No such seller (`404`).
    NotFound(String),
    /// The address already has an account: sign in (`409`).
    SignIn,
    /// The key was spent on a different request (`409`).
    Conflict(String),
    /// Already activated (`409`).
    AlreadyActivated,
    /// Too many checkouts from this address or origin (`429`).
    TooMany(String),
    /// The rail is unreachable; the same key retries cleanly (`503`).
    RailUnavailable(String),
    /// The rail refused the preparation (`502`).
    RailRefused(String),
}

/// A prepared checkout.
#[derive(Debug, Clone)]
pub struct Prepared {
    /// The row.
    pub checkout: CheckoutRow,
    /// Whether this answered a replayed key with the stored preparation.
    pub replayed: bool,
    /// The public key the browser initialises the rail with.
    pub browser_key: String,
    /// The disclosures the page renders verbatim.
    pub disclosures: Disclosures,
    /// The next legal bid, for the sheet.
    pub minimum_next_bid: Option<Money>,
    /// Where the rail sends the buyer back.
    pub return_url: String,
}

fn fingerprint(request: &PrepareRequest, email: &str, amount: Money) -> String {
    let print = RequestFingerprint::new("checkout.intent", FINGERPRINT_VERSION)
        .field(request.kind.as_str())
        .field(request.seller.as_deref().unwrap_or(""))
        .field(request.tag.as_deref().unwrap_or(""))
        .field(request.market.as_deref().unwrap_or(""))
        .field(&request.locale)
        .field(request.handle.as_deref().unwrap_or(""))
        .amount(amount)
        .field(email);
    with_handoff(print, request)
}

/// 256 bits from the OS RNG, hex — the read token.
fn mint_token() -> Result<String> {
    let mut bytes = [0_u8; 32];
    rand::rngs::OsRng
        .try_fill_bytes(&mut bytes)
        .map_err(|_| EverNowError::internal("the OS random source is unavailable"))?;
    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        // A hex nibble pair per byte; writing into one buffer avoids a String per byte.
        let _ = write!(hex, "{byte:02x}");
    }
    Ok(hex)
}

fn validate(request: &PrepareRequest) -> std::result::Result<String, PrepareRefusal> {
    engagement_ref(request.engagement_ref.as_deref()).map_err(PrepareRefusal::Invalid)?;
    return_to(request.kind, request.return_to.as_deref()).map_err(PrepareRefusal::Invalid)?;
    if request.accept.tos != LEGAL_VERSIONS.tos || request.accept.privacy != LEGAL_VERSIONS.privacy
    {
        return Err(PrepareRefusal::Invalid(format!(
            "the page displayed terms {}/{} but the current versions are {}/{}; reload",
            request.accept.tos, request.accept.privacy, LEGAL_VERSIONS.tos, LEGAL_VERSIONS.privacy
        )));
    }
    if request.idempotency_key.is_empty() || request.idempotency_key.len() > 128 {
        return Err(PrepareRefusal::Invalid(
            "an idempotency key must be 1–128 bytes".to_owned(),
        ));
    }
    let email = match (&request.session, &request.email) {
        // A session is always a person's, and a person has a mailbox. A seller account a
        // workspace owns has none and can hold no session (spec 034 FR-006); if one ever reached
        // here, the empty address is refused below as implausible rather than unwrapped.
        (Some(account), _) => account.email.clone().unwrap_or_default(),
        (None, Some(email)) => ever_now_auth::normalise_email(email),
        (None, None) => {
            return Err(PrepareRefusal::Invalid(
                "an email address is required when you are not signed in".to_owned(),
            ));
        }
    };
    let plausible = email.split_once('@').is_some_and(|(local, domain)| {
        !local.is_empty() && domain.contains('.') && !email.chars().any(char::is_whitespace)
    });
    if !plausible || email.len() > 254 {
        return Err(PrepareRefusal::Invalid(
            "that does not look like an e-mail address".to_owned(),
        ));
    }
    if let Some(amount) = request.amount
        && amount.minor() <= 0
    {
        return Err(PrepareRefusal::Invalid(
            "the amount must be positive".to_owned(),
        ));
    }
    Ok(email)
}

/// Prepares a checkout.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure; [`EverNowError::Money`] on arithmetic failure.
pub async fn prepare(
    pool: &PgPool,
    deps: &CheckoutDeps,
    request: &PrepareRequest,
    now: OffsetDateTime,
) -> Result<std::result::Result<Prepared, PrepareRefusal>> {
    prepare_offer(pool, deps, request, None, now).await
}

/// Prepares a checkout that may name an offer — the one field a `purchase` carries that no other
/// kind does (spec 037 FR-011). Every other kind is prepared exactly as [`prepare`] always has.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure; [`EverNowError::Money`] on arithmetic failure.
pub async fn prepare_offer(
    pool: &PgPool,
    deps: &CheckoutDeps,
    request: &PrepareRequest,
    offer: Option<Offer>,
    now: OffsetDateTime,
) -> Result<std::result::Result<Prepared, PrepareRefusal>> {
    prepare_named(pool, deps, request, offer.map(Named::Offer), now).await
}

/// Prepares the checkout of an approved trial's fee (spec 040 FR-011).
///
/// The caller read `application` without a lock, so what is decided from it here is decided again
/// when the payment books: an approval can run out while the applicant types a card number.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure; [`EverNowError::Internal`] for an approved
/// application with no fee, which its table cannot hold.
pub async fn prepare_trial(
    pool: &PgPool,
    deps: &CheckoutDeps,
    request: &PrepareRequest,
    application: &Application,
    now: OffsetDateTime,
) -> Result<std::result::Result<Prepared, PrepareRefusal>> {
    let named = Some(Named::Trial(application));
    prepare_named(pool, deps, request, named, now).await
}

/// What a checkout buys by name, where its request's own fields do not say.
#[derive(Debug, Clone, Copy)]
enum Named<'a> {
    /// A purchase's offer.
    Offer(Offer),
    /// The application a trial's fee is paid for.
    Trial(&'a Application),
}

impl Named<'_> {
    /// The fingerprint of the request that names it.
    fn fingerprint(self, request: &PrepareRequest, email: &str) -> String {
        match self {
            Self::Offer(offer) => purchase_fingerprint(request, offer, email),
            Self::Trial(application) => trial_fingerprint(request, application, email),
        }
    }

    /// What the payment's own record at the rail calls it.
    fn metadata(self) -> (&'static str, String) {
        match self {
            Self::Offer(offer) => ("offer", offer.token()),
            Self::Trial(application) => ("trial_application_id", application.id.clone()),
        }
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "one linear path: validate, quote, resolve the payer, prepare at the rail, write \
              the row — with the ordering constraints stated inline where they bite"
)]
async fn prepare_named(
    pool: &PgPool,
    deps: &CheckoutDeps,
    request: &PrepareRequest,
    named: Option<Named<'_>>,
    now: OffsetDateTime,
) -> Result<std::result::Result<Prepared, PrepareRefusal>> {
    let email = match validate(request) {
        Ok(email) => email,
        Err(refusal) => return Ok(Err(refusal)),
    };
    if let Err(refusal) = validate_named(request, named) {
        return Ok(Err(refusal));
    }
    let mut conn = pool.acquire().await.map_err(upstream)?;

    // A signed-out checkout may only MINT. An address that already has an account must sign in:
    // an unverified email must not be able to bid or claim as somebody's existing account.
    if request.session.is_none()
        && ever_now_auth::account_by_email(&mut conn, &email)
            .await?
            .is_some()
    {
        return Ok(Err(PrepareRefusal::SignIn));
    }

    // The quote: what the engine would decide, without booking. `email` and `now` ride in for the
    // claim lane's handle checks — the confusable wall and the soft-hold both need the buyer's
    // address (to name the hold and to exclude their own retries) and the clock (the hold window).
    //
    // A purchase's replay is answered from its ROW, before anything is quoted: the quote was frozen
    // there (FR-010), and a discount edited since — or an offer withdrawn — must neither re-price
    // the same request nor refuse it. A trial's likewise: once paid, its application has no fee left
    // to quote.
    let named_print = named.map(|named| named.fingerprint(request, &email));
    if let Some(print) = named_print.as_deref()
        && let Some(existing) = store::by_key(&mut conn, &request.idempotency_key).await?
    {
        let quote = stored_quote(&existing, named);
        return Ok(match check_replay(&existing.request_fingerprint, print) {
            Ok(()) => Ok(replay(deps, existing, &quote)),
            Err(conflict) => Err(PrepareRefusal::Conflict(format!(
                "idempotency key `{}` was already spent on a different checkout: {conflict}",
                ever_now_core::key_label(&request.idempotency_key)
            ))),
        });
    }
    let (quote, claim_seller, purchase_quote) = match named {
        Some(Named::Offer(offer)) => {
            match purchase_quote_for(&mut conn, request, offer, now).await? {
                Ok((quote, frozen)) => (quote, None, Some(frozen)),
                Err(refusal) => return Ok(Err(refusal)),
            }
        }
        Some(Named::Trial(application)) => match trial_quote(application, now)? {
            Ok(quote) => (quote, None, None),
            Err(refusal) => return Ok(Err(refusal)),
        },
        None => match quote_for(&mut conn, request, &email, now).await? {
            Ok((quote, claim_seller)) => (quote, claim_seller, None),
            Err(refusal) => return Ok(Err(refusal)),
        },
    };
    let print = named_print.unwrap_or_else(|| fingerprint(request, &email, quote.amount));

    // Replay: the same request under the same key answers with the stored preparation — the same
    // payment, the same browser credential. A different request under the key is refused.
    if let Some(existing) = store::by_key(&mut conn, &request.idempotency_key).await? {
        return Ok(match check_replay(&existing.request_fingerprint, &print) {
            Ok(()) => Ok(replay(deps, existing, &quote)),
            Err(conflict) => Err(PrepareRefusal::Conflict(format!(
                "idempotency key `{}` was already spent on a different checkout: {conflict}",
                ever_now_core::key_label(&request.idempotency_key)
            ))),
        });
    }

    // The limits. Counted before the rail is asked, so an over-limit caller creates nothing there.
    let since = now - RATE_WINDOW;
    if store::recent_by_email(&mut conn, &email, since).await? >= EMAIL_LIMIT {
        return Ok(Err(PrepareRefusal::TooMany(
            "too many checkouts started for that address. Try again shortly".to_owned(),
        )));
    }
    if let Some(ip) = request.client_ip.as_deref()
        && store::recent_by_ip(&mut conn, ip, since).await? >= IP_LIMIT
    {
        return Ok(Err(PrepareRefusal::TooMany(
            "too many checkouts started from here. Try again shortly".to_owned(),
        )));
    }

    // The payer object the rail already knows for this person, if any.
    let account_id = request.session.as_ref().map(|account| account.id.clone());
    let identity = match account_id.as_deref() {
        Some(id) => PayerIdentity::Account(id),
        None => PayerIdentity::Pending(&email),
    };
    let payer_is_account = account_id.is_some();
    let payer = deps
        .backend
        .payer_position(&mut conn, &deps.scope.platform_entity, identity)
        .await?;
    drop(conn);

    // ── network: prepare the payment, with no transaction open ───────────────
    let id = ulid::Ulid::new().to_string();
    let prepared = deps
        .backend
        .rail()
        .prepare_intent(PrepareIntent {
            entity: deps.scope.platform_entity.clone(),
            amount: quote.charged,
            capture: match quote.lane {
                Lane::Hold => CaptureMode::Deferred,
                Lane::Capture => CaptureMode::Immediate,
            },
            payer,
            payer_contact: email.clone(),
            payer_is_account,
            save_instrument: true,
            descriptor_suffix: None,
            metadata: {
                let mut metadata = metadata(
                    request,
                    &id,
                    &quote,
                    &deps.scope.platform_entity,
                    claim_seller.as_deref(),
                );
                if let Some((name, value)) = named.map(Named::metadata) {
                    metadata.insert(name.to_owned(), value);
                }
                metadata
            },
            idempotency_key: IdempotencyKey::scoped(&deps.scope.rail, &format!("checkout:{id}")),
        })
        .await;
    let prepared = match prepared {
        Ok(prepared) => prepared,
        Err(RailError::Retryable { message }) => {
            return Ok(Err(PrepareRefusal::RailUnavailable(message)));
        }
        Err(error) => return Ok(Err(PrepareRefusal::RailRefused(error.to_string()))),
    };

    // ── tx: the row and the payer mapping ────────────────────────────────────
    let mut conn = pool.acquire().await.map_err(upstream)?;
    let mut tx = conn.begin().await.map_err(upstream)?;
    let new = NewCheckout {
        id: id.clone(),
        public_token: mint_token()?,
        kind: request.kind,
        account_id: account_id.clone(),
        buyer_email: email.clone(),
        seller: request.seller.clone(),
        tag: request.tag.clone(),
        market: request.market.clone(),
        locale: request.locale.clone(),
        handle: claim_seller.clone().or_else(|| request.handle.clone()),
        amount: quote.amount,
        fee: quote.fee,
        fee_basis_minor: quote.fee_basis_minor,
        fee_month: quote
            .fee_basis_minor
            .map(|_| ever_now_core::month_start(now).date()),
        charged: quote.charged,
        lane: quote.lane,
        platform_entity: deps.scope.platform_entity.to_string(),
        rail: deps.scope.rail.to_string(),
        rail_mode: prepared.mode.as_str().to_owned(),
        rail_ref: prepared.reference.id.clone(),
        rail_payer: prepared.payer.as_ref().map(|payer| payer.id.clone()),
        browser_credential: prepared.browser_credential.expose().to_owned(),
        idempotency_key: request.idempotency_key.clone(),
        request_fingerprint: print.clone(),
        tos_version: LEGAL_VERSIONS.tos.to_owned(),
        privacy_version: LEGAL_VERSIONS.privacy.to_owned(),
        disclosures_version: LEGAL_VERSIONS.disclosures.to_owned(),
        client_ip: request.client_ip.clone(),
        purchase_quote,
        trial_application_id: match named {
            Some(Named::Trial(application)) => Some(application.id.clone()),
            _ => None,
        },
        // Checked in `validate`, and part of the fingerprint: a replay under the key carries the
        // same `ref`, or it is refused as a different request.
        engagement_ref: engagement_ref(request.engagement_ref.as_deref())
            .map_err(ever_now_core::EverNowError::invalid)?,
        // Likewise: checked in `validate`, part of the fingerprint, and validated against the
        // deployment's return origins by the caller before this function was reached.
        return_to: return_to(request.kind, request.return_to.as_deref())
            .map_err(ever_now_core::EverNowError::invalid)?,
    };
    let inserted = store::insert(&mut tx, &new).await?;
    if !inserted {
        // A concurrent preparation under the same key won. Answer from its row; the payment
        // this one made is inert (nobody holds its credential) and the sweep never sees it.
        tx.rollback().await.map_err(upstream)?;
        warn!(
            key = ever_now_core::key_label(&request.idempotency_key),
            "concurrent preparation"
        );
        let existing = store::by_key(&mut conn, &request.idempotency_key)
            .await?
            .ok_or_else(|| EverNowError::internal("the winning checkout vanished"))?;
        return Ok(match check_replay(&existing.request_fingerprint, &print) {
            Ok(()) => Ok(replay(deps, existing, &quote)),
            Err(conflict) => Err(PrepareRefusal::Conflict(conflict.to_string())),
        });
    }
    if let Some(position) = &prepared.payer {
        deps.backend
            .remember_payer(
                &mut tx,
                &deps.scope.platform_entity,
                identity,
                position,
                None,
                None,
            )
            .await?;
    }
    let held = match (request.kind, request.seller.as_deref()) {
        (Kind::Bid, Some(seller)) => {
            hold_operator_window(&mut tx, seller, &request.idempotency_key, now).await?
        }
        (Kind::Purchase, Some(seller)) => {
            hold_purchase_window(&mut tx, seller, &request.idempotency_key, now).await?
        }
        _ => Ok(()),
    };
    if let Err(no_start) = held {
        // The last unit went between the quote and this transaction. Nothing is recorded, and
        // the prepared payment is inert — nobody holds its credential, as on the concurrent
        // preparation path above.
        tx.rollback().await.map_err(upstream)?;
        return Ok(Err(PrepareRefusal::Invalid(no_start.to_owned())));
    }
    tx.commit().await.map_err(upstream)?;
    let checkout = store::by_id(&mut conn, &id)
        .await?
        .ok_or_else(|| EverNowError::internal("the checkout vanished after insert"))?;
    Ok(Ok(Prepared {
        return_url: return_url(&deps.web_url, &checkout),
        disclosures: disclosures_for(&checkout, &quote),
        minimum_next_bid: quote.minimum_next_bid,
        browser_key: prepared.browser_key,
        checkout,
        replayed: false,
    }))
}

/// Holds the operator window a buy-now checkout's start is in, in the transaction that records the
/// intent (spec 034 FR-040), under the bid's idempotency key — the key the booking re-presents, so
/// the sale is sold the start this checkout was shown. A `queue` listing, an open round (which
/// holds its own window), or a window taken since the quote holds nothing: the booking recomputes.
async fn hold_operator_window(
    conn: &mut sqlx::PgConnection,
    seller: &str,
    key: &str,
    now: OffsetDateTime,
) -> Result<std::result::Result<(), &'static str>> {
    use ever_now_plugin_auction::operator::{self, Holder, StartRule};
    let Some(listing) = ever_now_plugin_auction::store::read_listing(conn, seller).await? else {
        return Ok(Ok(()));
    };
    if listing.start_rule == StartRule::Queue
        || ever_now_plugin_auction::store::open_round(conn, &listing)
            .await?
            .is_some()
    {
        return Ok(Ok(()));
    }
    // The same earliest instant the buy-now is decided from (`service::idle_terms`). Taken with a
    // guarded counter move, so two checkouts racing for the last unit get different windows.
    let idle = listing.as_idle(now);
    let earliest = core::cmp::max(now + idle.lead_offset, idle.queue_until);
    Ok(
        match operator::hold_first(conn, seller, earliest, Holder::Checkout(key), now).await? {
            Some(_) => Ok(()),
            None => Err(operator::NO_START),
        },
    )
}

/// The refusal for a purchase that names no offer.
const NAME_THE_OFFER: &str = "a purchase names the offer it takes: `block` or `hours:<n>`";
/// The refusal for a trial's checkout that names no application.
const NAME_THE_APPLICATION: &str = "a trial names the approved application it pays for";

/// Holds the operator window a purchase checkout's start is in (spec 034 FR-040, spec 037 FR-016),
/// under the purchase's idempotency key, which the booking re-presents: the window of the start on
/// the earliest lane. A `queue` listing holds nothing; the booking recomputes.
async fn hold_purchase_window(
    conn: &mut sqlx::PgConnection,
    seller: &str,
    key: &str,
    now: OffsetDateTime,
) -> Result<std::result::Result<(), &'static str>> {
    use ever_now_plugin_auction::operator::{self, Holder, StartRule};
    let Some(listing) = ever_now_plugin_auction::store::read_listing(conn, seller).await? else {
        return Ok(Ok(()));
    };
    if listing.start_rule == StartRule::Queue {
        return Ok(Ok(()));
    }
    let concurrency = ever_now_plugin_profiles::store::concurrency(conn, seller).await?;
    let holder = Holder::Checkout(key);
    let start = ever_now_plugin_auction::service::purchase_start(
        conn,
        &listing,
        now,
        concurrency,
        Some(holder),
        true,
    )
    .await?;
    Ok(match start {
        Ok(start) => match start.window {
            // A guarded counter move: two checkouts racing for the last unit get different windows.
            Some(window) => {
                if operator::hold(conn, seller, window, holder, now).await? {
                    Ok(())
                } else {
                    Err(operator::NO_START)
                }
            }
            None => Ok(()),
        },
        Err(no_start) => Err(no_start),
    })
}

/// A purchase's refusals of its own shape, before anything is read: it names a seller and an
/// offer, and never an amount — the price is the seller's, not the buyer's (FR-011). Every other
/// kind refuses an offer it cannot use. A trial's are [`validate_trial`]'s.
fn validate_named(
    request: &PrepareRequest,
    named: Option<Named<'_>>,
) -> std::result::Result<(), PrepareRefusal> {
    let offer = match named {
        Some(Named::Trial(application)) => return validate_trial(request, application),
        Some(Named::Offer(offer)) => Some(offer),
        None => None,
    };
    match (request.kind, offer) {
        (Kind::Trial, None) => Err(PrepareRefusal::Invalid(NAME_THE_APPLICATION.to_owned())),
        (Kind::Purchase, None) => Err(PrepareRefusal::Invalid(NAME_THE_OFFER.to_owned())),
        (Kind::Purchase, Some(_)) if request.amount.is_some() => Err(PrepareRefusal::Invalid(
            "a purchase is priced by the seller: leave `amount_minor` out and name the offer"
                .to_owned(),
        )),
        (Kind::Purchase, Some(_)) if request.seller.is_none() => Err(PrepareRefusal::Invalid(
            "a purchase names its seller".to_owned(),
        )),
        (Kind::Purchase, Some(_)) | (_, None) => Ok(()),
        (_, Some(_)) => Err(PrepareRefusal::Invalid(
            "only a purchase names an offer".to_owned(),
        )),
    }
}

/// A trial's fee is paid by the applicant, signed in, at the price its approval froze (spec 040
/// FR-011). Somebody else's application is answered as one that does not exist.
fn validate_trial(
    request: &PrepareRequest,
    application: &Application,
) -> std::result::Result<(), PrepareRefusal> {
    if request.kind != Kind::Trial {
        return Err(PrepareRefusal::Invalid(
            "only a trial names an application".to_owned(),
        ));
    }
    if request.amount.is_some() {
        return Err(PrepareRefusal::Invalid(
            "a trial's fee was set when it was approved: leave `amount_minor` out".to_owned(),
        ));
    }
    let payer = request.session.as_ref().map(|account| account.id.as_str());
    let named_seller = request.seller.as_deref();
    if payer != Some(application.buyer_account.as_str())
        || named_seller != Some(application.seller_handle.as_str())
    {
        return Err(PrepareRefusal::NotFound(
            "no such trial application".to_owned(),
        ));
    }
    Ok(())
}

/// The canonical fingerprint of a trial's checkout: the application and the payer's address. The fee
/// is the approval's, so it is not part of what was asked for.
fn trial_fingerprint(request: &PrepareRequest, application: &Application, email: &str) -> String {
    let print = RequestFingerprint::new("checkout.trial", FINGERPRINT_VERSION)
        .field(&application.id)
        .field(email);
    with_handoff(print, request)
}

/// How long the trial of `application` lasts.
fn trial_length(application: &Application) -> Duration {
    Duration::hours(i64::from(application.hours))
}

/// A trial's quote: the fee its approval froze, with no buyer fee on it (FR-011, D124).
///
/// Always on the hold lane, whatever the trial's length: a payment that lands after the approval ran
/// out is then released, and nothing was ever taken.
fn trial_quote(
    application: &Application,
    now: OffsetDateTime,
) -> Result<std::result::Result<Quote, PrepareRefusal>> {
    if let Some(refusal) = ever_now_plugin_trials::refuse_payment(application, now) {
        return Ok(Err(PrepareRefusal::Conflict(format!(
            "{}: {}",
            refusal.code(),
            refusal.sentence()
        ))));
    }
    let fee = application.fee.ok_or_else(|| {
        EverNowError::internal(format!(
            "the approved application `{}` has no fee",
            application.id
        ))
    })?;
    Ok(Ok(Quote {
        amount: fee,
        fee: Money::zero(fee.currency()),
        fee_basis_minor: None,
        charged: fee,
        lane: Lane::Hold,
        block: Some(trial_length(application)),
        valid_days: application.valid_days,
        minimum_next_bid: None,
    }))
}

/// The canonical fingerprint of a purchase checkout: the seller, the offer, the buyer's address and
/// the `ref` when one is given — what was ASKED for. The price is the seller's and is frozen on the
/// row, so it is not part of the request's identity: a retry after a discount edit is the same
/// checkout. The `ref` is framed only when present, as in the bid fingerprint above (spec 033
/// FR-009): the same key under another `ref` is another request, refused rather than answered with
/// the first one's checkout and the second `ref` dropped.
fn purchase_fingerprint(request: &PrepareRequest, offer: Offer, email: &str) -> String {
    let print = RequestFingerprint::new("checkout.purchase", FINGERPRINT_VERSION)
        .field(request.seller.as_deref().unwrap_or(""))
        .field(&offer.token())
        .field(email);
    with_handoff(print, request)
}

/// A purchase's quote: the seller's price for the offer, the buyer fee from the buyer's month
/// (D115), the start on the earliest lane — and the JSON the row freezes (FR-010, FR-011).
async fn purchase_quote_for(
    conn: &mut sqlx::PgConnection,
    request: &PrepareRequest,
    offer: Offer,
    now: OffsetDateTime,
) -> Result<std::result::Result<(Quote, serde_json::Value), PrepareRefusal>> {
    let Some(seller) = request.seller.as_deref() else {
        return Ok(Err(PrepareRefusal::Invalid(
            "a purchase names its seller".to_owned(),
        )));
    };
    // D115, FR-003: the buyer's month so far; a signed-out checkout always mints a new account.
    let basis = match &request.session {
        Some(account) => {
            ever_now_plugin_auction::store::buyer_volume_since(
                conn,
                &account.id,
                ever_now_core::month_start(now),
            )
            .await?
        }
        None => 0,
    };
    let concurrency = ever_now_plugin_profiles::store::concurrency(conn, seller).await?;
    let workspace = ever_now_auth::workspace::workspace_of_account(conn, seller).await?;
    Ok(
        match quote::quote_purchase(
            conn,
            seller,
            offer,
            basis,
            now,
            &AuctionPolicy::defaults(),
            SellerFacts {
                concurrency,
                workspace: workspace.as_deref(),
            },
        )
        .await?
        {
            Ok(quoted) => Ok(quoted),
            Err(QuoteRefusal::NotFound(what)) => Err(PrepareRefusal::NotFound(what)),
            Err(QuoteRefusal::Rejected(reason)) => Err(PrepareRefusal::Invalid(reason)),
            Err(QuoteRefusal::AlreadyActivated) => Err(PrepareRefusal::AlreadyActivated),
        },
    )
}

/// A stored checkout's quote, for answering its replay: the amounts on its row and the length its
/// frozen quote, or its trial's application, names.
fn stored_quote(row: &CheckoutRow, named: Option<Named<'_>>) -> Quote {
    let block = match named {
        Some(Named::Trial(application)) => Some(trial_length(application)),
        _ => row
            .purchase_quote
            .as_ref()
            .and_then(|quote| quote["block_minutes"].as_i64())
            .map(Duration::minutes),
    };
    let valid_days = match named {
        Some(Named::Trial(application)) => application.valid_days,
        _ => None,
    };
    Quote {
        amount: row.amount,
        fee: row.fee,
        fee_basis_minor: None,
        charged: row.charged,
        lane: row.lane,
        block,
        valid_days,
        minimum_next_bid: None,
    }
}

/// The quote for the request's kind, plus the handle a claim books under.
async fn quote_for(
    conn: &mut sqlx::PgConnection,
    request: &PrepareRequest,
    email: &str,
    now: OffsetDateTime,
) -> Result<std::result::Result<(Quote, Option<String>), PrepareRefusal>> {
    match request.kind {
        Kind::Bid => {
            let (Some(seller), Some(amount)) = (request.seller.as_deref(), request.amount) else {
                return Ok(Err(PrepareRefusal::Invalid(
                    "a bid names its seller and its amount".to_owned(),
                )));
            };
            // D115, FR-003: the buyer's month so far. A signed-out checkout always mints a new
            // account (an address that has one must sign in, above), so it starts from zero.
            let basis = match &request.session {
                Some(account) => {
                    ever_now_plugin_auction::store::buyer_volume_since(
                        conn,
                        &account.id,
                        ever_now_core::month_start(now),
                    )
                    .await?
                }
                None => 0,
            };
            Ok(
                match quote::quote_bid(conn, seller, amount, basis, now, &AuctionPolicy::defaults())
                    .await?
                {
                    Ok(quote) => Ok((quote, None)),
                    Err(QuoteRefusal::NotFound(what)) => Err(PrepareRefusal::NotFound(what)),
                    Err(QuoteRefusal::Rejected(reason)) => Err(PrepareRefusal::Invalid(reason)),
                    Err(QuoteRefusal::AlreadyActivated) => Err(PrepareRefusal::AlreadyActivated),
                },
            )
        }
        Kind::Claim => claim_quote(conn, request, email, now).await,
        // Quoted by `purchase_quote_for` and `trial_quote`: `validate_named` refuses either without
        // what it names.
        Kind::Purchase => Ok(Err(PrepareRefusal::Invalid(NAME_THE_OFFER.to_owned()))),
        Kind::Trial => Ok(Err(PrepareRefusal::Invalid(
            NAME_THE_APPLICATION.to_owned(),
        ))),
        Kind::Activation => {
            let activated = match &request.session {
                Some(account) => ever_now_auth::activated_at(conn, &account.id)
                    .await?
                    .is_some(),
                None => false,
            };
            Ok(
                quote::quote_activation(activated, &ActivationPolicy::defaults())
                    .map(|quote| (quote, None))
                    .map_err(|_| PrepareRefusal::AlreadyActivated),
            )
        }
    }
}

/// The claim arm of [`quote_for`]: the handle, the board rule, then the price.
async fn claim_quote(
    conn: &mut sqlx::PgConnection,
    request: &PrepareRequest,
    email: &str,
    now: OffsetDateTime,
) -> Result<std::result::Result<(Quote, Option<String>), PrepareRefusal>> {
    let (Some(tag), Some(market), Some(amount)) = (
        request.tag.as_deref(),
        request.market.as_deref(),
        request.amount,
    ) else {
        return Ok(Err(PrepareRefusal::Invalid(
            "a claim names its tag, its market and its amount".to_owned(),
        )));
    };
    let seller = match claim_handle(conn, request, email, now).await? {
        Ok(handle) => handle,
        Err(refusal) => return Ok(Err(refusal)),
    };
    // The board rule (D54.1, D118; spec 032 FR-005), for the handle the rank is bought for —
    // AFTER `claim_handle`, and that order is what keeps a signed-out caller from reading a
    // seller's kind off this refusal. Every handle an account holds is refused there as taken
    // before it is judged here, and every seller who can be deactivated holds one (spec 034
    // US9.2), so what a stranger can still learn here is the kind of a handle nobody holds —
    // which its board rows already print — or that nobody has said. The preparation limits are
    // no help in this ordering either way: they count prepared rows, and a refusal writes none.
    //
    // Judged again by the booking under the seller's lock, because a kind can change between
    // this sheet and the payment.
    if let Some(refused) = crate::seller_kind::board_refusal(conn, &seller, market).await? {
        return Ok(Err(PrepareRefusal::Invalid(refused)));
    }
    let claim = ClaimRequest {
        seller: seller.clone(),
        // A quote composes NO money — `quote_claim` reads the amount, the tag and the standing,
        // and returns a price. The session's account id is carried anyway when there is one, so
        // this struct never travels with a payer that would be wrong if somebody later handed it
        // to `place_claim`; the booking lane (`booking::run_engine`) builds its own from the
        // buyer it actually charged.
        payer: request
            .session
            .as_ref()
            .map(|account| account.id.clone())
            .unwrap_or_default(),
        tag: tag.to_owned(),
        locale: request.locale.clone(),
        market: market.to_owned(),
        amount,
        idempotency_key: request.idempotency_key.clone(),
        rail_ref: None,
    };
    let quoted = quote::quote_claim(conn, &claim, now, &RankPolicy::defaults())
        .await
        .map_err(|error| match error {
            EverNowError::Invalid(message) => EverNowError::Invalid(message),
            other => other,
        });
    Ok(match quoted {
        Ok(Ok(quote)) => Ok((quote, Some(seller))),
        Ok(Err(QuoteRefusal::Rejected(reason))) => Err(PrepareRefusal::Invalid(reason)),
        Ok(Err(QuoteRefusal::NotFound(what))) => Err(PrepareRefusal::NotFound(what)),
        Ok(Err(QuoteRefusal::AlreadyActivated)) => Err(PrepareRefusal::AlreadyActivated),
        Err(EverNowError::Invalid(message)) => Err(PrepareRefusal::Invalid(message)),
        Err(error) => return Err(error),
    })
}

/// The handle a claim is bought for: the session's own, or — for an account with none yet, or a
/// signed-out seller-to-be — the one asked for, checked available now and again at booking.
///
/// Three walls guard a MINTING claim, in order: the name must be well-formed and unreserved
/// (`is_claimable_handle`, D84), not already taken exactly (`account_by_handle`), and not a
/// confusable of a reserved slug or an existing handle (D97 §4). A fourth, the soft-hold, refuses
/// a handle another guest's pending intent is mid-checkout on (spec 007 US3) so two buyers can
/// never both pay for one name.
async fn claim_handle(
    conn: &mut sqlx::PgConnection,
    request: &PrepareRequest,
    email: &str,
    now: OffsetDateTime,
) -> Result<std::result::Result<String, PrepareRefusal>> {
    if let Some(held) = request.session.as_ref().and_then(|a| a.handle.clone()) {
        if let Some(wanted) = &request.handle
            && wanted != &held
        {
            return Ok(Err(PrepareRefusal::Invalid(format!(
                "you sell under `{held}`, and rank is bought for your own handle"
            ))));
        }
        // A seller who already holds a handle owns it outright — no hold, no confusable check: the
        // name is theirs, and rank is bought for it.
        return Ok(Ok(held));
    }
    let Some(wanted) = request.handle.clone() else {
        return Ok(Err(PrepareRefusal::Invalid(
            "a claim names the handle it is bought for".to_owned(),
        )));
    };
    if !is_claimable_handle(&wanted) {
        return Ok(Err(PrepareRefusal::Invalid(
            "handles are 3–30 characters, lowercase letter first, letters/digits/hyphens; \
             reserved names are pages, never sellers"
                .to_owned(),
        )));
    }
    if ever_now_auth::account_by_handle(conn, &wanted)
        .await?
        .is_some()
    {
        return Ok(Err(PrepareRefusal::Invalid(format!(
            "the handle `{wanted}` is taken"
        ))));
    }
    // The confusable wall (D97 §4): a look-alike of a reserved slug (`evern0w` for `evernow`) or of a
    // handle already taken (`wren-hal1iday-4c` for a live `wren-halliday-4c`) is refused at claim
    // time. The exact checks above have already run, so a hit here is a genuine near-miss, not the
    // same name. `Invalid`, like the "taken" sibling above; D88/D96's staff release is the escape
    // hatch for a false positive.
    if reserved_confusable(&wanted).is_some() {
        return Ok(Err(PrepareRefusal::Invalid(
            "that handle is too close to a reserved name. Pick another".to_owned(),
        )));
    }
    if let Some(existing) = ever_now_auth::handle_confusable_with_existing(conn, &wanted).await? {
        return Ok(Err(PrepareRefusal::Invalid(format!(
            "that handle is too close to `{existing}`, which is taken. Pick another"
        ))));
    }
    // The soft-hold (spec 007 US3). A pending claim intent for this handle from ANOTHER address,
    // inside the hold window, refuses this one — so the second buyer never starts a payment they
    // are bound to lose. `Conflict` (409): the sheet says to try again shortly, not that the name
    // is wrong. The buyer's own address is excluded, so their own retry is never self-blocked.
    if store::handle_held_by_other(conn, &wanted, email, now - HANDLE_HOLD_WINDOW).await? {
        return Ok(Err(PrepareRefusal::Conflict(
            "that handle is held by a checkout already in progress. Try again shortly".to_owned(),
        )));
    }
    Ok(Ok(wanted))
}

fn metadata(
    request: &PrepareRequest,
    id: &str,
    quote: &Quote,
    entity: &ever_now_core::PlatformEntity,
    claim_seller: Option<&str>,
) -> BTreeMap<String, String> {
    let mut metadata = BTreeMap::new();
    metadata.insert("checkout_id".to_owned(), id.to_owned());
    metadata.insert("kind".to_owned(), request.kind.as_str().to_owned());
    metadata.insert("amount_minor".to_owned(), quote.amount.minor().to_string());
    metadata.insert("fee_minor".to_owned(), quote.fee.minor().to_string());
    metadata.insert(
        "currency".to_owned(),
        quote.amount.currency().code().to_owned(),
    );
    metadata.insert(
        "idempotency_key".to_owned(),
        request.idempotency_key.clone(),
    );
    metadata.insert("entity".to_owned(), entity.to_string());
    metadata.insert("lane".to_owned(), quote.lane.as_str().to_owned());
    if let Some(seller) = &request.seller {
        metadata.insert("seller".to_owned(), seller.clone());
    }
    if let Some(tag) = &request.tag {
        metadata.insert("tag".to_owned(), tag.clone());
        metadata.insert(
            "market".to_owned(),
            request.market.clone().unwrap_or_default(),
        );
        metadata.insert("locale".to_owned(), request.locale.clone());
    }
    if let Some(handle) = claim_seller {
        metadata.insert("handle".to_owned(), handle.to_owned());
    }
    metadata
}

fn replay(deps: &CheckoutDeps, existing: CheckoutRow, quote: &Quote) -> Prepared {
    Prepared {
        return_url: return_url(&deps.web_url, &existing),
        disclosures: disclosures_for(&existing, quote),
        minimum_next_bid: quote.minimum_next_bid,
        browser_key: String::new(),
        checkout: existing,
        replayed: true,
    }
}

fn return_url(web_url: &str, checkout: &CheckoutRow) -> String {
    format!(
        "{web_url}/pay/return?checkout={}&token={}",
        checkout.id, checkout.public_token
    )
}

fn disclosures_for(checkout: &CheckoutRow, quote: &Quote) -> Disclosures {
    let said = disclosures::for_kind(
        checkout.kind,
        checkout.seller.as_deref(),
        checkout.tag.as_deref(),
        quote.block,
        checkout.lane,
        checkout.charged,
        checkout.purchase_quote.as_ref(),
    );
    match (quote.block, quote.valid_days) {
        (Some(length), Some(days)) => said.for_trial_hours(length, days),
        _ => said,
    }
}

fn upstream(error: impl core::fmt::Display) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}
