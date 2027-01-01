// SPDX-License-Identifier: Apache-2.0
//! The `PaymentRail` implementation over async-stripe.
//!
//! # The one rule of this module
//!
//! **No stripe type crosses a public signature** (ruling D67). Everything from the `stripe_*`
//! crates is an implementation detail: requests go out as the contract's rail-neutral types,
//! references come back as opaque [`RailRef`]s, and failures are folded into the contract's
//! three-way [`RailError`]. If a caller can name a Stripe type through this crate, the seam has
//! failed.
//!
//! # Lifecycle mapping
//!
//! | contract | Stripe |
//! |---|---|
//! | `authorize` (adopt) | `GET /payment_intents/{id}` — verify `requires_capture` for the amount |
//! | `authorize` (off-session) | `POST /payment_intents` with `capture_method=manual`, confirmed |
//! | `capture` (with hold) | `POST /payment_intents/{id}/capture` |
//! | `capture` (adopt) | `GET` the intent; capture it if held, take its charge if succeeded |
//! | `capture` (outright) | `POST /payment_intents`, automatic capture, confirmed |
//! | `release` | `POST /payment_intents/{id}/cancel` — already-cancelled is success |
//! | `refund` | `POST /refunds` against the capture's charge |
//! | `transfer` | `POST /transfers` with `source_transaction` — the allocated-funds shape |
//! | `payout` | `POST /payouts` on the payee's connected account |
//!
//! A capture's [`RailRef`] carries the **charge** id rather than the payment-intent id, because
//! the charge is the object both refunds and `source_transaction` transfers are made against —
//! returning the intent would force every later call to resolve it again.
//!
//! # Adopting, not duplicating
//!
//! A checkout places its own `PaymentIntent` in the buyer's browser. When the worker later asks
//! this rail to `authorize` or `capture` that movement, it names the intent
//! (`existing_hold` / `existing`) and this rail **retrieves and verifies** it — status, amount,
//! currency, capture method — instead of creating a second one. That keeps one bookkeeping
//! mechanism (the worker's `ever_now_rail_call` row) and makes the ledger's optimistic hold a fact
//! confirmed against the rail before the movement is marked succeeded.

use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::collections::{BTreeMap, HashMap};

use async_trait::async_trait;
use ever_now_core::{Money, PlatformEntity, Rail};
use ever_now_payments_api::{
    AuthorizeRequest, CaptureRequest, IdempotencyKey, PayeeRef, PayerRef, PaymentRail, PaymentRisk,
    PayoutRequest, RailCapture, RailError, RailHold, RailMode, RailPayout, RailRef, RailRefund,
    RailTransfer, RefundRequest, RefundStatus, ReleaseRequest, TransferRequest,
};
use ever_now_plugin_api::{PluginError, PluginResult};
use stripe::StripeRequest as _;
use stripe_core::payment_intent::{
    CancelPaymentIntent, CapturePaymentIntent, CreatePaymentIntent, RetrievePaymentIntent,
};
use stripe_core::payout::CreatePayout;
use stripe_core::refund::CreateRefund;
use stripe_shared::{ApiErrorsType, PaymentIntentCaptureMethod, PaymentIntentStatus};
use time::OffsetDateTime;

use crate::MANIFEST;
use crate::config::{EntityConfig, PayeeMapping, PayerMapping, StripeConfig};
use crate::mode::{LIVE_ACK_ENV, classify_publishable, classify_secret, live_gate};

/// One platform entity's live gateway: its client and its per-entity settings (ruling D66 —
/// credentials are per-entity configuration, and the entity on each request selects the block).
pub(crate) struct Gateway {
    pub(crate) client: stripe::Client,
    pub(crate) mode: RailMode,
    pub(crate) statement_descriptor: String,
    /// Served to the browser; `None` when the deployment has no checkout surface.
    pub(crate) publishable_key: Option<String>,
    /// The platform-events endpoint secret; `None` refuses every platform delivery as
    /// not configured.
    pub(crate) webhook_secret: Option<String>,
    /// The connected-accounts endpoint secret.
    pub(crate) connect_webhook_secret: Option<String>,
    /// The key that turns a card fingerprint into a value this deployment may STORE.
    ///
    /// `None` records no card identity at all — see [`instrument_digest`] for why that is the
    /// only honest fallback and the raw fingerprint is not one.
    pub(crate) linkage_pepper: Option<Vec<u8>>,
    pub(crate) payout_countries: Vec<String>,
    payers: BTreeMap<String, PayerMapping>,
    payees: BTreeMap<String, PayeeMapping>,
}

/// The Stripe rail. Constructed once at plugin init, shared as `Arc<dyn PaymentRail>` and
/// `Arc<dyn CheckoutRail>`.
pub struct StripeRail {
    rail: Rail,
    gateways: HashMap<String, Gateway>,
}

/// Deliberately manual: a derived `Debug` would walk into the Stripe client, and the client holds
/// the secret key. Entity keys and modes are the only things worth printing and the only things
/// safe to.
impl std::fmt::Debug for StripeRail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StripeRail")
            .field(
                "entities",
                &self
                    .gateways
                    .iter()
                    .map(|(key, gateway)| (key.as_str(), gateway.mode.as_str()))
                    .collect::<Vec<_>>(),
            )
            .finish_non_exhaustive()
    }
}

impl StripeRail {
    /// Builds the rail, resolving each entity's secrets through `resolve_secret` — the name of
    /// the variable goes in, the secret comes out, and the secret goes nowhere but the client.
    ///
    /// Injectable so tests can supply secrets without touching the process environment (which is
    /// `unsafe` to mutate in edition 2024, and this workspace forbids unsafe code).
    ///
    /// # Errors
    /// [`PluginError::Init`] naming the entity and the **variable** — never a value — when a
    /// secret cannot be resolved, is of an unrecognisable shape, or is a live key without D81's
    /// gate (`live_allowed` in config AND `EVER_NOW_STRIPE_LIVE_MODE_ACK` typed).
    pub fn from_parts(
        config: &StripeConfig,
        resolve_secret: impl Fn(&str) -> Option<String>,
    ) -> PluginResult<Self> {
        let mut gateways = HashMap::new();
        let ack = resolve_secret(LIVE_ACK_ENV);
        for (key, entity) in &config.entities {
            let secret = resolve_secret(&entity.secret_key_env).ok_or_else(|| {
                PluginError::init(
                    MANIFEST.id,
                    format!(
                        "entity `{key}`: environment variable `{}` is not set",
                        entity.secret_key_env
                    ),
                )
            })?;
            let mode = classify_secret(&entity.secret_key_env, &secret)?;
            live_gate(key, mode, entity.live_allowed, ack.as_deref())?;
            let publishable_key = resolve_secret(&entity.publishable_key_env);
            if let Some(publishable) = &publishable_key {
                let browser_mode = classify_publishable(&entity.publishable_key_env, publishable)?;
                if browser_mode != mode {
                    return Err(PluginError::init(
                        MANIFEST.id,
                        format!(
                            "entity `{key}`: `{}` is a {} key while `{}` is a {} key — the browser \
                             and the server would prepare payments in different modes",
                            entity.publishable_key_env,
                            browser_mode.as_str(),
                            entity.secret_key_env,
                            mode.as_str()
                        ),
                    ));
                }
            }
            if !entity.payers.is_empty() || !entity.payees.is_empty() {
                tracing::warn!(
                    entity = key.as_str(),
                    payers = ?entity.payers.keys().collect::<Vec<_>>(),
                    payees = ?entity.payees.keys().collect::<Vec<_>>(),
                    "config-map payer/payee mappings are deprecated fallbacks; these accounts \
                     have no row in p_payments_stripe yet"
                );
            }
            let gateway = Self::gateway_for(entity, secret, mode, publishable_key, &resolve_secret);
            if gateway.linkage_pepper.is_none() {
                // An absence that is otherwise invisible, and expensive to discover late.
                //
                // Without a pepper the rail records no card identity at all, so D10's
                // shared-instrument linkage has no input — and an integrity check that finds
                // nothing looks exactly like one that finds nothing because there is nothing to
                // find. Months of payments would pass before anyone asked why no link was ever
                // reported, and the evidence for those months would be permanently gone: the
                // fingerprint lives at Stripe on charges already made, and no backfill can
                // recover what was never digested under a pepper that did not exist.
                //
                // Named variable, never a value — the same rule every other secret here follows.
                tracing::warn!(
                    entity = key.as_str(),
                    variable = entity.linkage_pepper_env.as_str(),
                    "no linkage pepper configured: card identity will NOT be recorded, so D10's \n                     shared-instrument linkage has no input in this deployment"
                );
            }
            gateways.insert(key.clone(), gateway);
        }
        Ok(Self {
            rail: Rail::new("stripe")
                .unwrap_or_else(|_| unreachable!("`stripe` is a valid rail key")),
            gateways,
        })
    }

    fn gateway_for(
        entity: &EntityConfig,
        secret: String,
        mode: RailMode,
        publishable_key: Option<String>,
        resolve_secret: &impl Fn(&str) -> Option<String>,
    ) -> Gateway {
        Gateway {
            client: stripe::Client::new(secret),
            mode,
            statement_descriptor: entity.statement_descriptor.clone(),
            publishable_key,
            webhook_secret: resolve_secret(&entity.webhook_secret_env),
            connect_webhook_secret: resolve_secret(&entity.connect_webhook_secret_env),
            linkage_pepper: resolve_secret(&entity.linkage_pepper_env)
                .filter(|pepper| !pepper.is_empty())
                .map(String::into_bytes),
            payout_countries: entity.payout_countries.clone(),
            payers: entity.payers.clone(),
            payees: entity.payees.clone(),
        }
    }

    /// Builds the rail from the process environment — the production path.
    ///
    /// # Errors
    /// As [`StripeRail::from_parts`].
    pub fn from_env(config: &StripeConfig) -> PluginResult<Self> {
        Self::from_parts(config, |name| std::env::var(name).ok())
    }

    /// The mode an entity's credentials are in, for the boot log and the checkout response.
    #[must_use]
    pub fn mode(&self, entity: &PlatformEntity) -> Option<RailMode> {
        self.gateways
            .get(entity.as_str())
            .map(|gateway| gateway.mode)
    }

    /// Whether this entity records card identity at all — FR-040's input, present or absent.
    ///
    /// `false` means the deployment configured no linkage pepper, so every instrument it writes
    /// has an unknown card. Exposed rather than left to the boot log because the difference
    /// between "no links because nobody shared a card" and "no links because nothing was ever
    /// recorded" is invisible downstream, and a test that asserts a log line asserts formatting.
    #[must_use]
    pub fn linkage_ready(&self, entity: &PlatformEntity) -> bool {
        self.gateways
            .get(entity.as_str())
            .is_some_and(|gateway| gateway.linkage_pepper.is_some())
    }

    /// Whether ANY configured entity records card identity — the deployment-wide answer.
    ///
    /// [`Self::linkage_ready`] answers per entity and is the precise question. This one exists for
    /// the callers that have no entity in hand, and it errs the same way: a deployment with no
    /// pepper anywhere says `false` loudly rather than letting an empty linkage answer pass for
    /// "everyone here is a stranger".
    #[must_use]
    pub fn any_linkage_ready(&self) -> bool {
        self.gateways
            .values()
            .any(|gateway| gateway.linkage_pepper.is_some())
    }

    /// The rail's own identity.
    #[must_use]
    pub fn rail_key(&self) -> &Rail {
        &self.rail
    }

    pub(crate) fn gateway(&self, entity: &PlatformEntity) -> Result<&Gateway, RailError> {
        self.gateways
            .get(entity.as_str())
            .ok_or_else(|| RailError::Permanent {
                message: format!("no stripe credentials configured for platform entity `{entity}`"),
            })
    }

    /// A reference is only meaningful on the rail that minted it; anything else is a replay
    /// against the wrong rail — the exact bug scoped idempotency keys exist to prevent.
    pub(crate) fn own_reference<'a>(
        &self,
        reference: &'a RailRef,
        what: &str,
    ) -> Result<&'a str, RailError> {
        if reference.rail == self.rail {
            Ok(&reference.id)
        } else {
            Err(RailError::Permanent {
                message: format!(
                    "{what} reference `{}` belongs to rail `{}`, not `{}`",
                    reference.id, reference.rail, self.rail
                ),
            })
        }
    }

    fn instrument(
        &self,
        gateway: &Gateway,
        payer: &PayerRef,
    ) -> Result<(Option<String>, String), RailError> {
        if let Some(instrument) = &payer.instrument {
            let id = self.own_reference(instrument, "payment instrument")?;
            // A saved instrument is charged under the customer it is attached to. The caller
            // resolved both from the plugin's schema and hands them over as `cus_…:pm_…`; a bare
            // `pm_…` is a one-off instrument with no customer.
            return Ok(match id.split_once(':') {
                Some((customer, method)) => (Some(customer.to_owned()), method.to_owned()),
                None => (None, id.to_owned()),
            });
        }
        let account = payer.account.to_string();
        gateway.payers.get(&account).map_or_else(
            || {
                Err(RailError::Permanent {
                    message: format!("no payment instrument on file for account `{account}`"),
                })
            },
            |mapping| Ok((mapping.customer.clone(), mapping.payment_method.clone())),
        )
    }

    fn position(&self, gateway: &Gateway, payee: &PayeeRef) -> Result<String, RailError> {
        if let Some(position) = &payee.position {
            let id = self.own_reference(position, "payee position")?;
            return Ok(id.to_owned());
        }
        let account = payee.account.to_string();
        gateway.payees.get(&account).map_or_else(
            || {
                Err(RailError::Permanent {
                    message: format!("no receiving position on file for account `{account}`"),
                })
            },
            |mapping| Ok(mapping.account.clone()),
        )
    }

    /// Retrieves an intent with its charge expanded — the one read every adopt and inspect runs.
    pub(crate) async fn retrieve_intent(
        &self,
        gateway: &Gateway,
        intent_id: &str,
        what: &str,
    ) -> Result<stripe_shared::PaymentIntent, RailError> {
        RetrievePaymentIntent::new(intent_id)
            .expand(vec!["latest_charge".to_owned()])
            .send(&gateway.client)
            .await
            .map_err(|error| map_error(what, error))
    }
}

pub(crate) fn positive_minor(amount: Money) -> Result<i64, RailError> {
    if amount.is_positive() {
        Ok(amount.minor())
    } else {
        Err(RailError::Permanent {
            message: format!("rail amounts must be positive, got {amount}"),
        })
    }
}

pub(crate) fn stripe_currency(amount: Money) -> Result<stripe_types::Currency, RailError> {
    match amount.currency() {
        ever_now_core::Currency::Usd => Ok(stripe_types::Currency::USD),
        other => Err(RailError::Permanent {
            message: format!("currency {other} is not wired on the stripe rail"),
        }),
    }
}

pub(crate) fn strategy(key: &IdempotencyKey) -> Result<stripe::RequestStrategy, RailError> {
    let key = stripe::IdempotencyKey::new(key.as_str()).map_err(|error| RailError::Permanent {
        message: format!("idempotency key rejected: {error}"),
    })?;
    Ok(stripe::RequestStrategy::Idempotent(key))
}

/// The charge behind a payment intent — the object refunds and transfers are made against.
pub(crate) fn charge_reference(intent: &stripe_shared::PaymentIntent) -> Result<String, RailError> {
    match intent.latest_charge.as_ref() {
        Some(stripe_types::Expandable::Id(id)) => Ok(id.to_string()),
        Some(stripe_types::Expandable::Object(charge)) => Ok(charge.id.to_string()),
        None => Err(RailError::Permanent {
            message: format!(
                "payment intent `{}` reports no charge; the rail's answer contradicts a capture \
                 that just succeeded — do not retry, inspect",
                intent.id
            ),
        }),
    }
}

/// The per-card authorisation horizon, when the charge is expanded and states one.
pub(crate) fn capture_before(intent: &stripe_shared::PaymentIntent) -> Option<OffsetDateTime> {
    match intent.latest_charge.as_ref()? {
        stripe_types::Expandable::Object(charge) => charge
            .payment_method_details
            .as_ref()?
            .card
            .as_ref()?
            .capture_before
            .and_then(|seconds| OffsetDateTime::from_unix_timestamp(seconds).ok()),
        stripe_types::Expandable::Id(_) => None,
    }
}

/// The card's fingerprint — the stable identity of the CARD, not of the saved instrument.
///
/// # Why this is the thing D10 means and `pm_…` is not
///
/// A payment-method id is per-customer: the same physical card saved by two accounts gets two
/// different `pm_` ids, so a wash-trade check keyed on it would find two strangers where there is
/// one party. Stripe's fingerprint is the same string for the same card across every customer on
/// the account, which is exactly what D10 means by *"board credit only from distinct payment
/// fingerprints"* and what spec 019 FR-040 means by *"shared payment instrument"*.
///
/// # Why no extra API call
///
/// It rides on `payment_method_details.card` of the CHARGE, and `retrieve_intent` already expands
/// `latest_charge` for the authorisation horizon — see `capture_before` directly above, which walks
/// the same path. So this costs nothing new on a request the money path already makes.
///
/// `None` is a real and common answer: the charge is not expanded, the intent has not charged yet,
/// or the method is not a card. **It must never be taken for "not linked"** — the absence of a
/// fingerprint says nothing about the card, and a linkage query that treats a NULL as "distinct"
/// grants board credit on missing evidence rather than on evidence of distinctness.
///
/// 🛑 **The value this returns may never be stored, logged or sent anywhere.** It is a reusable
/// provider identifier and FR-043 forbids keeping one. Its only legitimate consumer is
/// [`instrument_digest`], one call away, which is why this function is `pub(crate)` and why the
/// digest is taken at the boundary rather than somewhere more convenient downstream.
pub(crate) fn card_fingerprint(intent: &stripe_shared::PaymentIntent) -> Option<String> {
    match intent.latest_charge.as_ref()? {
        stripe_types::Expandable::Object(charge) => charge
            .payment_method_details
            .as_ref()?
            .card
            .as_ref()?
            .fingerprint
            .clone(),
        stripe_types::Expandable::Id(_) => None,
    }
}

/// What Radar said of an intent's charge, and where its card was issued (spec 040 FR-018), off the
/// same expanded `latest_charge` as [`card_fingerprint`]. `None` before there is a charge.
pub(crate) fn charge_risk(intent: &stripe_shared::PaymentIntent) -> Option<PaymentRisk> {
    let stripe_types::Expandable::Object(charge) = intent.latest_charge.as_ref()? else {
        return None;
    };
    let card = charge
        .payment_method_details
        .as_ref()
        .and_then(|details| details.card.as_ref());
    Some(PaymentRisk {
        level: charge
            .outcome
            .as_ref()
            .and_then(|outcome| outcome.risk_level.clone()),
        card_country: card.and_then(|card| card.country.clone()),
    })
}

/// The peppered digest of a card's fingerprint — what may be STORED, where the raw may not.
///
/// # Why the raw fingerprint cannot be the stored value
///
/// Spec 019 FR-043 requires board credit to turn on distinct payment fingerprints *"without
/// storing/displaying raw instruments or **reusable provider identifiers**"*. Stripe's
/// `card.fingerprint` is exactly a reusable provider identifier: it is Stripe's own string, stable
/// across every customer on the account, and it is the value their documentation offers for
/// recognising the same card number across sign-ups. Keeping it at rest is the thing the
/// requirement names, and the first build of this column did precisely that.
///
/// # What a digest keeps and what it gives up
///
/// HMAC-SHA256 under a deployment-held pepper preserves the ONE property linkage needs — two
/// observations of the same card produce the same string — and gives up every other use. The
/// stored value cannot be handed to Stripe, cannot be correlated against another deployment's
/// rows, and says nothing about the card if the table is read by someone who should not have it.
/// A plain SHA-256 would not do: the space of fingerprints is enumerable from any Stripe account,
/// so an unkeyed hash is the identifier again with an extra step.
///
/// # The pepper is not optional, and its absence is not a fallback
///
/// `None` pepper means `None` digest — never the raw value. A deployment that has not configured
/// one records no card identity at all and the linkage input stays honestly unknown, which is a
/// state the schema and the rule already handle. Falling back to the raw string would satisfy
/// every test in this repository while breaking the one requirement this function exists for.
///
/// Rotating the pepper re-keys every future observation and orphans every stored one: the same
/// card read before and after rotation produces two digests and reads as two cards. That is a real
/// cost and it is the right default — a pepper is rotated because it may have leaked, and a leaked
/// pepper makes the old digests exactly the reusable identifier they were meant not to be.
#[must_use]
pub(crate) fn instrument_digest(pepper: &[u8], fingerprint: &str) -> String {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(pepper)
        .unwrap_or_else(|_| unreachable!("HMAC accepts a key of any length"));
    mac.update(b"ever_now/instrument/1\0");
    mac.update(fingerprint.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

/// The instrument an intent was paid with, as an opaque reference.
pub(crate) fn instrument_reference(
    rail: &Rail,
    intent: &stripe_shared::PaymentIntent,
) -> Option<RailRef> {
    let method = match intent.payment_method.as_ref()? {
        stripe_types::Expandable::Id(id) => id.to_string(),
        stripe_types::Expandable::Object(method) => method.id.to_string(),
    };
    Some(RailRef::new(rail.clone(), method))
}

/// The customer an intent was paid under, as an opaque reference.
pub(crate) fn payer_reference(
    rail: &Rail,
    intent: &stripe_shared::PaymentIntent,
) -> Option<RailRef> {
    let customer = match intent.customer.as_ref()? {
        stripe_types::Expandable::Id(id) => id.to_string(),
        stripe_types::Expandable::Object(customer) => customer.id.to_string(),
    };
    Some(RailRef::new(rail.clone(), customer))
}

/// Verifies that an intent the caller wants to adopt is for exactly the money the movement books.
fn verify_amount(intent: &stripe_shared::PaymentIntent, amount: Money) -> Result<(), RailError> {
    let expected = stripe_currency(amount)?;
    if intent.amount != amount.minor() || intent.currency != expected {
        return Err(RailError::Permanent {
            message: format!(
                "payment intent `{}` is for {} {} but the movement books {amount}; refusing to \
                 adopt a payment for different money",
                intent.id,
                intent.amount,
                intent.currency.to_string().to_uppercase()
            ),
        });
    }
    Ok(())
}

/// Folds a Stripe API failure into the contract's three-way vocabulary.
///
/// Factored from [`map_error`] so the classification — the part a wrong answer turns into a
/// retry storm or an abandoned payment — is testable without constructing client errors.
fn classify(kind: &ApiErrorsType, http_status: u16, detail: String) -> RailError {
    match kind {
        // The instrument said no. Retrying the same card is how a marketplace gets fined.
        ApiErrorsType::CardError => RailError::Declined { reason: detail },
        // Stripe's own side failing (5xx) or throttling (429) — same call, same key, later.
        _ if http_status == 429 || http_status >= 500 => RailError::Retryable { message: detail },
        ApiErrorsType::ApiError => RailError::Retryable { message: detail },
        // Idempotency conflicts and malformed requests reproduce on every retry.
        _ => RailError::Permanent { message: detail },
    }
}

pub(crate) fn map_error(what: &str, error: stripe::StripeError) -> RailError {
    match error {
        stripe::StripeError::Stripe(api, http_status) => {
            let cause = api
                .decline_code
                .clone()
                .or_else(|| api.code.as_ref().map(|code| code.as_str().to_owned()))
                .or_else(|| api.message.clone())
                .unwrap_or_else(|| "no detail from stripe".to_owned());
            classify(
                &api.type_,
                http_status,
                format!("{what}: {}", without_keys(&cause)),
            )
        }
        stripe::StripeError::ClientError(message) => RailError::Retryable {
            message: format!("{what}: {}", without_keys(&message)),
        },
        stripe::StripeError::Timeout => RailError::Retryable {
            message: format!("{what}: request timed out"),
        },
        error @ (stripe::StripeError::JSONDeserialize(_) | stripe::StripeError::ConfigError(_)) => {
            RailError::Permanent {
                message: format!("{what}: {}", without_keys(&error.to_string())),
            }
        }
    }
}

/// The prefixes of the secrets Stripe issues: secret, restricted and publishable keys, test and
/// live, and a webhook endpoint's signing secret.
const KEY_PREFIXES: [&str; 7] = [
    "sk_test_", "sk_live_", "rk_test_", "rk_live_", "pk_test_", "pk_live_", "whsec_",
];

/// `message`, with anything shaped like a Stripe key withheld.
///
/// Stripe quotes the key back in some refusals, masked to its prefix and its last four
/// characters: `Invalid API Key provided: sk_test_****WXYZ`, `The provided key 'sk_test_****WXYZ'
/// does not have access to account …`. The first of those has no error code, so the sentence is
/// the only thing that names the refusal, and it is what [`map_error`] reports. A masked key is
/// still part of a secret, and these messages are printed on a terminal, logged, and stored on
/// parked jobs: so no message this rail reports carries one, masked or whole.
///
/// A key is a prefix **at the start of a word** followed by the key's own alphabet: letters,
/// digits, underscores, and the asterisks of a mask. The word boundary is what leaves
/// `mark_live_show@example.com` and `/desk_test_lab` alone (the prefix is in the middle of a
/// word there), and the alphabet is what leaves the full stop after a key where it was.
pub(crate) fn without_keys(message: &str) -> String {
    let mut clean = String::with_capacity(message.len());
    let mut rest = message;
    // Whether the character before `rest` could be part of a word: a prefix after one is not the
    // start of a key.
    let mut in_word = false;
    while let Some(first) = rest.chars().next() {
        let key = if in_word {
            None
        } else {
            KEY_PREFIXES
                .iter()
                .find_map(|prefix| rest.strip_prefix(*prefix))
        };
        if let Some(body) = key {
            let end = body
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '*' || c == '_'))
                .unwrap_or(body.len());
            clean.push_str("[key withheld]");
            rest = &body[end..];
            // Whatever ended the key is not part of a word, or the key would not have ended.
            in_word = false;
        } else {
            clean.push(first);
            rest = &rest[first.len_utf8()..];
            in_word = first.is_alphanumeric();
        }
    }
    clean
}

#[async_trait]
impl PaymentRail for StripeRail {
    fn rail(&self) -> &Rail {
        &self.rail
    }

    async fn authorize(&self, request: AuthorizeRequest) -> Result<RailHold, RailError> {
        let gateway = self.gateway(&request.entity)?;
        let minor = positive_minor(request.amount)?;
        let currency = stripe_currency(request.amount)?;

        // ADOPT: the checkout already authorised this in the buyer's browser. Retrieve and verify
        // — the read-back that confirms the ledger's optimistic hold against the rail — and never
        // create a second intent. A hold that died between the webhook and this call (issuer
        // reversal, expiry on a slow queue) is a Permanent answer, which the worker compensates
        // exactly and parks: the books go back to zero by the existing mechanism.
        if let Some(existing) = &request.existing_hold {
            let intent_id = self.own_reference(existing, "hold")?;
            let intent = self
                .retrieve_intent(gateway, intent_id, "adopt hold")
                .await?;
            if !matches!(intent.status, PaymentIntentStatus::RequiresCapture) {
                return Err(RailError::Permanent {
                    message: format!(
                        "hold no longer capturable: payment intent `{intent_id}` is `{}`",
                        intent.status.as_str()
                    ),
                });
            }
            if !matches!(intent.capture_method, PaymentIntentCaptureMethod::Manual) {
                return Err(RailError::Permanent {
                    message: format!(
                        "payment intent `{intent_id}` is not a manual-capture hold (`{}`)",
                        intent.capture_method.as_str()
                    ),
                });
            }
            verify_amount(&intent, request.amount)?;
            return Ok(RailHold {
                reference: RailRef::new(self.rail.clone(), intent.id.to_string()),
                amount: request.amount,
                expires_at: capture_before(&intent),
                instrument: instrument_reference(&self.rail, &intent),
                payer_contact: intent.receipt_email.clone(),
            });
        }

        let (customer, payment_method) = self.instrument(gateway, &request.payer)?;
        let mut create = CreatePaymentIntent::new(minor, currency)
            .payment_method(payment_method)
            .payment_method_types(vec!["card".to_owned()])
            .capture_method(PaymentIntentCaptureMethod::Manual)
            .confirm(true)
            .statement_descriptor_suffix(gateway.statement_descriptor.clone());
        if let Some(customer) = customer {
            create = create.customer(customer);
        }
        let intent = create
            .expand(vec!["latest_charge".to_owned()])
            .customize()
            .request_strategy(strategy(&request.idempotency_key)?)
            .send(&gateway.client)
            .await
            .map_err(|error| map_error("authorize", error))?;

        if !matches!(intent.status, PaymentIntentStatus::RequiresCapture) {
            return Err(RailError::Permanent {
                message: format!(
                    "authorize left the payment in state `{}`; a hold requires `requires_capture`",
                    intent.status.as_str()
                ),
            });
        }
        Ok(RailHold {
            reference: RailRef::new(self.rail.clone(), intent.id.to_string()),
            amount: request.amount,
            expires_at: capture_before(&intent),
            instrument: instrument_reference(&self.rail, &intent),
            payer_contact: intent.receipt_email.clone(),
        })
    }

    async fn capture(&self, request: CaptureRequest) -> Result<RailCapture, RailError> {
        let gateway = self.gateway(&request.entity)?;
        let minor = positive_minor(request.amount)?;

        // A checkout's payment: capture it if it is still held, ADOPT it if the rail already
        // took the money (automatic-capture checkouts). Either way the amount is verified and the
        // instrument is never charged a second time.
        if let Some(existing) = &request.existing {
            let intent_id = self.own_reference(existing, "payment")?;
            let intent = self
                .retrieve_intent(gateway, intent_id, "adopt capture")
                .await?;
            verify_amount(&intent, request.amount)?;
            let intent = match intent.status {
                PaymentIntentStatus::Succeeded => intent,
                PaymentIntentStatus::RequiresCapture => CapturePaymentIntent::new(intent_id)
                    .amount_to_capture(minor)
                    .expand(vec!["latest_charge".to_owned()])
                    .customize()
                    .request_strategy(strategy(&request.idempotency_key)?)
                    .send(&gateway.client)
                    .await
                    .map_err(|error| map_error("capture", error))?,
                // Still being decided by the rail: the same call later may succeed, so the
                // worker's backoff ladder is the right reaction, not a park.
                PaymentIntentStatus::Processing => {
                    return Err(RailError::Retryable {
                        message: format!(
                            "payment intent `{intent_id}` is still processing; ask again later"
                        ),
                    });
                }
                other => {
                    return Err(RailError::Permanent {
                        message: format!(
                            "payment intent `{intent_id}` is `{}`; nothing to capture or adopt",
                            other.as_str()
                        ),
                    });
                }
            };
            return Ok(RailCapture {
                reference: RailRef::new(self.rail.clone(), charge_reference(&intent)?),
                amount: request.amount,
                instrument: instrument_reference(&self.rail, &intent),
                payer_contact: intent.receipt_email.clone(),
            });
        }

        let intent = if let Some(hold) = &request.hold {
            let hold_id = self.own_reference(hold, "hold")?;
            CapturePaymentIntent::new(hold_id)
                .amount_to_capture(minor)
                .expand(vec!["latest_charge".to_owned()])
                .customize()
                .request_strategy(strategy(&request.idempotency_key)?)
                .send(&gateway.client)
                .await
                .map_err(|error| map_error("capture", error))?
        } else {
            let currency = stripe_currency(request.amount)?;
            let (customer, payment_method) = self.instrument(gateway, &request.payer)?;
            let mut create = CreatePaymentIntent::new(minor, currency)
                .payment_method(payment_method)
                .payment_method_types(vec!["card".to_owned()])
                .confirm(true)
                .statement_descriptor_suffix(gateway.statement_descriptor.clone());
            if let Some(customer) = customer {
                create = create.customer(customer);
            }
            create
                .expand(vec!["latest_charge".to_owned()])
                .customize()
                .request_strategy(strategy(&request.idempotency_key)?)
                .send(&gateway.client)
                .await
                .map_err(|error| map_error("charge", error))?
        };

        // `processing` is a legitimate in-flight state on non-card methods; both mean the rail
        // accepted the capture.
        if !matches!(
            intent.status,
            PaymentIntentStatus::Succeeded | PaymentIntentStatus::Processing
        ) {
            return Err(RailError::Permanent {
                message: format!(
                    "capture left the payment in state `{}`",
                    intent.status.as_str()
                ),
            });
        }
        Ok(RailCapture {
            reference: RailRef::new(self.rail.clone(), charge_reference(&intent)?),
            amount: request.amount,
            instrument: instrument_reference(&self.rail, &intent),
            payer_contact: intent.receipt_email.clone(),
        })
    }

    async fn release(&self, request: ReleaseRequest) -> Result<(), RailError> {
        let gateway = self.gateway(&request.entity)?;
        let hold_id = self.own_reference(&request.hold, "hold")?;

        let cancelled = CancelPaymentIntent::new(hold_id)
            .send(&gateway.client)
            .await;
        match cancelled {
            Ok(_) => Ok(()),
            Err(error) => {
                // Releasing is idempotent by contract: if the intent is already cancelled — a
                // retried job, a race with expiry — the money is back and this call succeeded.
                // Confirmed against the rail, never assumed from the error text.
                let current = RetrievePaymentIntent::new(hold_id)
                    .send(&gateway.client)
                    .await;
                if let Ok(intent) = current
                    && matches!(intent.status, PaymentIntentStatus::Canceled)
                {
                    return Ok(());
                }
                Err(map_error("release", error))
            }
        }
    }

    async fn refund(&self, request: RefundRequest) -> Result<RailRefund, RailError> {
        let gateway = self.gateway(&request.entity)?;
        let minor = positive_minor(request.amount)?;
        let capture_id = self.own_reference(&request.capture, "capture")?;

        let mut create = CreateRefund::new().amount(minor);
        // A capture reference is normally the charge; a payment-intent id is accepted for
        // resilience since Stripe can resolve either. This branch is rail-internal knowledge,
        // which is exactly where such knowledge is allowed to live.
        if capture_id.starts_with("pi_") {
            create = create.payment_intent(capture_id.to_owned());
        } else {
            create = create.charge(capture_id.to_owned());
        }
        let refund = create
            .customize()
            .request_strategy(strategy(&request.idempotency_key)?)
            .send(&gateway.client)
            .await
            .map_err(|error| map_error("refund", error))?;

        let status = match refund.status.as_deref() {
            Some("succeeded") => RefundStatus::Settled,
            Some("failed" | "canceled") => RefundStatus::Failed {
                reason: refund
                    .failure_reason
                    .clone()
                    .unwrap_or_else(|| "unknown".to_owned()),
            },
            // `pending`, `requires_action`, or an unrecognised state: committed, not landed —
            // the webhook resolves it, exactly as the two-phase ledger commands expect.
            _ => RefundStatus::Pending,
        };
        Ok(RailRefund {
            reference: RailRef::new(self.rail.clone(), refund.id.to_string()),
            amount: request.amount,
            status,
        })
    }

    async fn transfer(&self, request: TransferRequest) -> Result<RailTransfer, RailError> {
        let gateway = self.gateway(&request.entity)?;
        let minor = positive_minor(request.amount)?;
        let currency = stripe_currency(request.amount)?;
        let source = self.own_reference(&request.source_capture, "source capture")?;
        let destination = self.position(gateway, &request.payee)?;

        let transfer = stripe_connect::transfer::CreateTransfer::new(currency, destination)
            .amount(minor)
            .source_transaction(source.to_owned())
            .customize()
            .request_strategy(strategy(&request.idempotency_key)?)
            .send(&gateway.client)
            .await
            .map_err(|error| map_error("transfer", error))?;

        Ok(RailTransfer {
            reference: RailRef::new(self.rail.clone(), transfer.id.to_string()),
            amount: request.amount,
        })
    }

    async fn payout(&self, request: PayoutRequest) -> Result<RailPayout, RailError> {
        let gateway = self.gateway(&request.entity)?;
        let minor = positive_minor(request.amount)?;
        let currency = stripe_currency(request.amount)?;
        let account = self.position(gateway, &request.payee)?;

        // The payout runs ON the connected account: the seller's balance moves to the seller's
        // bank. D3's trust ladder decides when this is called; the rail only obeys.
        let payout = CreatePayout::new(minor, currency)
            .customize()
            .account_id(stripe_shared::AccountId::from(account.as_str()))
            .request_strategy(strategy(&request.idempotency_key)?)
            .send(&gateway.client)
            .await
            .map_err(|error| map_error("payout", error))?;

        Ok(RailPayout {
            reference: RailRef::new(self.rail.clone(), payout.id.to_string()),
            amount: request.amount,
        })
    }
}

#[cfg(test)]
pub(crate) mod tests_support {
    use serde_json::json;

    use super::StripeRail;
    use crate::config::StripeConfig;

    /// A test-mode rail with placeholder secrets, for tests that never reach the network.
    pub(crate) fn test_rail() -> StripeRail {
        let config = StripeConfig::parse(&json!({
            "entities": {
                "ever-technologies-ltd": {
                    "secret_key_env": "EVER_NOW_TEST_STRIPE_KEY",
                    "publishable_key_env": "EVER_NOW_TEST_STRIPE_PK",
                    "webhook_secret_env": "EVER_NOW_TEST_STRIPE_WHSEC"
                }
            }
        }))
        .expect("valid config");
        StripeRail::from_parts(&config, |name| match name {
            "EVER_NOW_TEST_STRIPE_KEY" => Some("sk_test_placeholder".to_owned()),
            "EVER_NOW_TEST_STRIPE_PK" => Some("pk_test_placeholder".to_owned()),
            "EVER_NOW_TEST_STRIPE_WHSEC" => Some("whsec_test_placeholder".to_owned()),
            _ => None,
        })
        .expect("rail builds")
    }
}

#[cfg(test)]
mod tests {
    use ever_now_core::{Currency, Money, PlatformEntity, Rail};
    use ever_now_payments_api::{
        AuthorizeRequest, CaptureRequest, IdempotencyKey, PayerRef, PaymentRail, RailError,
        RailMode, RailRef, TransferRequest,
    };
    use serde_json::json;
    use stripe_shared::ApiErrorsType;

    use super::tests_support::test_rail;
    use super::{StripeRail, classify, instrument_digest, without_keys};
    use crate::config::StripeConfig;
    use crate::mode::{LIVE_ACK, LIVE_ACK_ENV};

    const USD: Currency = Currency::Usd;

    fn entity() -> PlatformEntity {
        PlatformEntity::new("ever-technologies-ltd").unwrap()
    }

    fn rail() -> StripeRail {
        test_rail()
    }

    fn key(rail: &StripeRail, name: &str) -> IdempotencyKey {
        IdempotencyKey::scoped(rail.rail(), name)
    }

    #[test]
    fn classification_tells_retry_from_give_up() {
        // A card decline must never be retried against the same instrument.
        let declined = classify(&ApiErrorsType::CardError, 402, "card_declined".into());
        assert!(
            matches!(declined, RailError::Declined { .. }),
            "got {declined:?}"
        );
        assert!(!declined.is_retryable());

        // Stripe's side failing or throttling: same call, same key, later.
        for (kind, status) in [
            (ApiErrorsType::ApiError, 500),
            (ApiErrorsType::InvalidRequestError, 500),
            (ApiErrorsType::Unknown("rate_limit_error".into()), 429),
        ] {
            let error = classify(&kind, status, "upstream".into());
            assert!(
                error.is_retryable(),
                "{kind:?}/{status} must retry, got {error:?}"
            );
        }

        // Controls: the classifier must be able to say "give up", or poison retries forever.
        for kind in [
            ApiErrorsType::InvalidRequestError,
            ApiErrorsType::IdempotencyError,
        ] {
            let error = classify(&kind, 400, "bad request".into());
            assert!(
                matches!(error, RailError::Permanent { .. }),
                "{kind:?}/400 must be permanent, got {error:?}"
            );
        }
    }

    /// Stripe quotes the key back, masked, in the refusals that are about the key. Nothing this
    /// rail reports repeats it: not the masked form, and not a whole key either.
    #[test]
    fn no_reported_message_carries_a_key_masked_or_whole() {
        for (said, kept) in [
            (
                "Invalid API Key provided: sk_test_**************************WXYZ",
                "Invalid API Key provided: [key withheld]",
            ),
            (
                "The provided key 'sk_live_********************ab12' does not have access to account 'acct_1' (or that account does not exist).",
                "The provided key '[key withheld]' does not have access to account 'acct_1' (or that account does not exist).",
            ),
            // The full stop after a key is the sentence's, not the key's.
            (
                "Expired API Key provided: rk_test_*********************9zZ. Roll it.",
                "Expired API Key provided: [key withheld]. Roll it.",
            ),
            (
                "the signing secret whsec_AbCdEf0123456789 did not match",
                "the signing secret [key withheld] did not match",
            ),
            ("(sk_test_aaaa1111)", "([key withheld])"),
            ("pk_live_51AbCdEfGh", "[key withheld]"),
            (
                "two: sk_test_aaaa1111 and sk_test_bbbb2222",
                "two: [key withheld] and [key withheld]",
            ),
        ] {
            assert_eq!(without_keys(said), kept, "{said}");
        }
        // The controls: what is not a key is not touched, an account id and other languages
        // included.
        for plain in [
            "You can only create new accounts if you've signed up for Connect",
            "No such account: 'acct_1NoSuchAccountXXXXXX'",
            "create express account: country_unsupported",
            "le compte n'existe pas — ещё раз",
            "",
            // A prefix in the middle of a word is not the start of a key.
            "mark_live_show@example.com",
            "see /desk_test_lab for the fixture",
            "risk_live_review and task_test_plan are not keys, nor is ещёsk_test_x",
            "the prefix alone: twhsec_ is a word, and so is desk_live_",
        ] {
            assert_eq!(without_keys(plain), plain);
        }
    }

    #[test]
    fn a_missing_secret_names_the_variable_and_fails_the_boot() {
        let config = StripeConfig::parse(&json!({
            "entities": {
                "ever-technologies-ltd": { "secret_key_env": "EVER_NOW_STRIPE_KEY_NOT_SET_ANYWHERE" }
            }
        }))
        .expect("valid config");
        let error = StripeRail::from_parts(&config, |_| None).expect_err("no secret resolvable");
        let message = error.to_string();
        assert!(
            message.contains("EVER_NOW_STRIPE_KEY_NOT_SET_ANYWHERE"),
            "the operator must learn WHICH variable to set, got: {message}"
        );
    }

    /// D81: a live key boots only through the gate; a test key never needs it. The refusal names
    /// the entity and the variable and never the key.
    #[test]
    fn a_live_key_refuses_to_boot_until_counsel_is_acknowledged() {
        let config = StripeConfig::parse(&json!({
            "entities": { "ever-technologies-ltd": { "secret_key_env": "K", "live_allowed": true } }
        }))
        .expect("valid config");
        let live = |name: &str| (name == "K").then(|| "sk_live_SHOULD_NOT_APPEAR".to_owned());
        let error = StripeRail::from_parts(&config, live).expect_err("no acknowledgement");
        let message = error.to_string();
        assert!(message.contains("D81"), "{message}");
        assert!(message.contains("ever-technologies-ltd"), "{message}");
        assert!(!message.contains("SHOULD_NOT_APPEAR"), "echoed: {message}");

        // Not allowed in config: refused even WITH the acknowledgement.
        let locked = StripeConfig::parse(&json!({
            "entities": { "ever-technologies-ltd": { "secret_key_env": "K" } }
        }))
        .expect("valid config");
        let acked = |name: &str| match name {
            "K" => Some("sk_live_SHOULD_NOT_APPEAR".to_owned()),
            LIVE_ACK_ENV => Some(LIVE_ACK.to_owned()),
            _ => None,
        };
        assert!(StripeRail::from_parts(&locked, acked).is_err());

        // The control: both present, the rail boots in live mode.
        let rail = StripeRail::from_parts(&config, acked).expect("counsel signed");
        assert_eq!(rail.mode(&entity()), Some(RailMode::Live));
        // And the ordinary case: a test key is test mode with no ceremony.
        assert_eq!(test_rail().mode(&entity()), Some(RailMode::Test));
    }

    /// A publishable key on the other side of the test/live line from the secret is a browser
    /// initialised for one mode while the server prepares the other — refused at boot.
    #[test]
    fn a_publishable_key_of_the_other_mode_is_refused() {
        let config = StripeConfig::parse(&json!({
            "entities": { "ever-technologies-ltd": {
                "secret_key_env": "S", "publishable_key_env": "P" } }
        }))
        .expect("valid config");
        let mixed = |name: &str| match name {
            "S" => Some("sk_test_x".to_owned()),
            "P" => Some("pk_live_x".to_owned()),
            _ => None,
        };
        let error = StripeRail::from_parts(&config, mixed).expect_err("mixed modes");
        assert!(error.to_string().contains("different modes"), "{error}");
        let matched = |name: &str| match name {
            "S" => Some("sk_test_x".to_owned()),
            "P" => Some("pk_test_x".to_owned()),
            _ => None,
        };
        StripeRail::from_parts(&config, matched).expect("matched modes boot");
    }

    #[tokio::test]
    async fn an_unconfigured_entity_is_refused_before_any_network_call() {
        let rail = rail();
        let error = rail
            .authorize(AuthorizeRequest {
                entity: PlatformEntity::new("ever-co-ltd").unwrap(),
                payer: PayerRef {
                    account: ulid::Ulid::nil(),
                    instrument: None,
                },
                amount: Money::from_minor(1_000, USD),
                hold_until: None,
                idempotency_key: key(&rail, "auth-1"),
                existing_hold: None,
            })
            .await
            .expect_err("no credentials for ever-co-ltd");
        assert!(
            matches!(error, RailError::Permanent { .. }),
            "got {error:?}"
        );
    }

    #[tokio::test]
    async fn a_reference_minted_by_another_rail_is_refused() {
        let rail = rail();
        // A hold from the fake rail replayed against Stripe is the cross-rail replay the scoped
        // keys and rail-stamped references exist to stop — on the adopt path too.
        let foreign = RailRef::new(Rail::new("fake").unwrap(), "fake_hold_1");
        let error = rail
            .capture(CaptureRequest {
                entity: entity(),
                hold: Some(foreign.clone()),
                payer: PayerRef {
                    account: ulid::Ulid::nil(),
                    instrument: None,
                },
                amount: Money::from_minor(1_000, USD),
                idempotency_key: key(&rail, "cap-1"),
                existing: None,
            })
            .await
            .expect_err("foreign reference");
        assert!(
            matches!(error, RailError::Permanent { .. }),
            "got {error:?}"
        );
        let error = rail
            .authorize(AuthorizeRequest {
                entity: entity(),
                payer: PayerRef {
                    account: ulid::Ulid::nil(),
                    instrument: None,
                },
                amount: Money::from_minor(1_000, USD),
                hold_until: None,
                idempotency_key: key(&rail, "auth-2"),
                existing_hold: Some(foreign),
            })
            .await
            .expect_err("foreign hold to adopt");
        assert!(
            matches!(error, RailError::Permanent { .. }),
            "got {error:?}"
        );
    }

    #[tokio::test]
    async fn a_payer_with_nothing_on_file_is_a_permanent_error() {
        let rail = rail();
        let error = rail
            .authorize(AuthorizeRequest {
                entity: entity(),
                payer: PayerRef {
                    account: ulid::Ulid::nil(),
                    instrument: None,
                },
                amount: Money::from_minor(1_000, USD),
                hold_until: None,
                idempotency_key: key(&rail, "auth-1"),
                existing_hold: None,
            })
            .await
            .expect_err("no instrument mapped");
        assert!(
            matches!(error, RailError::Permanent { .. }),
            "got {error:?}"
        );
    }

    #[tokio::test]
    async fn transfers_reject_foreign_sources_and_nonpositive_amounts_before_the_network() {
        let rail = rail();
        let base = TransferRequest {
            entity: entity(),
            payee: ever_now_payments_api::PayeeRef {
                account: ulid::Ulid::nil(),
                position: None,
            },
            amount: Money::from_minor(1_000, USD),
            source_capture: RailRef::new(Rail::new("fake").unwrap(), "fake_cap_1"),
            idempotency_key: key(&rail, "tr-1"),
        };
        let error = rail
            .transfer(base.clone())
            .await
            .expect_err("foreign source");
        assert!(
            matches!(error, RailError::Permanent { .. }),
            "got {error:?}"
        );

        let error = rail
            .transfer(TransferRequest {
                amount: Money::from_minor(0, USD),
                source_capture: RailRef::new(Rail::new("stripe").unwrap(), "ch_1"),
                ..base
            })
            .await
            .expect_err("zero amount");
        assert!(
            matches!(error, RailError::Permanent { .. }),
            "got {error:?}"
        );
    }
    /// The one property a linkage rule needs, and the three it must not have.
    ///
    /// FR-043 forbids storing a reusable provider identifier, and Stripe's card fingerprint is one.
    /// The digest keeps equality and gives up everything else — so each assertion here is paired
    /// with the case that would pass if the function were the wrong thing:
    ///
    /// - the same card twice must agree, or linkage can never find a link;
    /// - two cards must differ, or everyone is one party;
    /// - **two peppers must differ**, which is what separates a keyed digest from a plain hash —
    ///   an unkeyed SHA-256 would satisfy the first two and still be the provider's identifier with
    ///   an extra step, because the space of fingerprints is enumerable from any Stripe account;
    /// - the digest must not BE the fingerprint, which is the requirement stated as an assertion.
    #[test]
    fn the_digest_keeps_equality_and_gives_up_the_identifier() {
        let pepper = b"pepper-one";
        let other_pepper = b"pepper-two";
        let card = "fp_1A2b3C4d5E6f";
        let other_card = "fp_ZZZZZZZZZZZZ";

        let digest = instrument_digest(pepper, card);
        assert_eq!(
            digest,
            instrument_digest(pepper, card),
            "the same card under the same pepper must give the same string — without this a \
             linkage rule finds nothing and passes vacuously"
        );
        assert_ne!(
            digest,
            instrument_digest(pepper, other_card),
            "two different cards must not collide into one party"
        );
        assert_ne!(
            digest,
            instrument_digest(other_pepper, card),
            "the pepper must be load-bearing: an unkeyed hash would pass both assertions above and \
             still be Stripe's identifier with one extra step, since the fingerprint space is \
             enumerable from any Stripe account"
        );
        assert!(
            !digest.contains(card) && digest != card,
            "the stored value must not be the provider's identifier — that is the whole of FR-043"
        );
        assert_eq!(
            digest.len(),
            64,
            "hex of SHA-256, so the column's shape is fixed and a raw fingerprint (~16 chars) \
             written here by mistake would be visible at a glance"
        );
    }
    /// A deployment with no pepper records no card identity, and says so where a test can read it.
    ///
    /// The control is the same config with a pepper: without it, `false` is also what a broken
    /// accessor, a misspelled variable name or an entity lookup that missed would return.
    #[test]
    fn a_rail_without_a_pepper_reports_that_it_records_no_card_identity() {
        let config = StripeConfig::parse(&json!({
            "entities": {
                "ever-technologies-ltd": {
                    "secret_key_env": "KEY",
                    "linkage_pepper_env": "PEPPER"
                }
            }
        }))
        .expect("config is valid");
        let entity = PlatformEntity::new("ever-technologies-ltd").expect("valid entity");

        let blind = StripeRail::from_parts(&config, |name| match name {
            "KEY" => Some("sk_test_x".to_owned()),
            _ => None,
        })
        .expect("a test key boots");
        assert!(
            !blind.linkage_ready(&entity),
            "no pepper means no card identity is ever recorded — and that must be legible, or an \
             integrity check that finds nothing is indistinguishable from one that is broken"
        );

        let seeing = StripeRail::from_parts(&config, |name| match name {
            "KEY" => Some("sk_test_x".to_owned()),
            "PEPPER" => Some("a-pepper".to_owned()),
            _ => None,
        })
        .expect("a test key boots");
        assert!(
            seeing.linkage_ready(&entity),
            "the control: the same config WITH a pepper reports ready, so the assertion above is \
             about the pepper and not about the accessor"
        );

        // An entity this rail never configured is not ready either, and for a different reason —
        // asked about a stranger, the honest answer is the same as asked about a blind deployment.
        let other = PlatformEntity::new("someone-else-ltd").expect("valid entity");
        assert!(!seeing.linkage_ready(&other));
    }
}
