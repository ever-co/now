// SPDX-License-Identifier: Apache-2.0
//! The `CheckoutRail` implementation over async-stripe: the buyer's own interaction.
//!
//! Same rule as the payment rail: no Stripe type crosses a public signature. What leaves here is
//! the contract's six-state [`Inspected`], opaque references, and a redacted browser credential.
//!
//! # The launch method set is `card`
//!
//! Every payment is prepared with `payment_method_types: ["card"]` (D72 §2.4: USD launch).
//! Deliberately not `automatic_payment_methods`: a delayed-notification method (a bank debit)
//! can sit in `processing` for days, and under a seven-day manual hold that is a payment nobody
//! can void, capture or book. With cards only, every prepared payment is either awaiting the
//! payer, held, captured, cancelled or failed — the states the handlers know how to act on.

use std::collections::HashMap;

use async_trait::async_trait;
use ever_now_core::{Money, PlatformEntity};
use ever_now_payments_api::{
    CaptureMode, CheckoutRail, HostedSession, Inspected, InspectedStatus, Notification,
    NotificationAudience, NotificationError, OnboardPayee, OnboardingLink, PayeeReadiness,
    PayeeStanding, PrepareHosted, PrepareIntent, PreparedIntent, RailError, RailMode, RailRef,
    Secret, VoidOutcome,
};
use stripe::StripeRequest as _;
use stripe_checkout::checkout_session::{
    CreateCheckoutSession, CreateCheckoutSessionLineItems, CreateCheckoutSessionLineItemsPriceData,
    CreateCheckoutSessionPaymentIntentData, CreateCheckoutSessionPaymentIntentDataCaptureMethod,
    CreateCheckoutSessionPaymentIntentDataSetupFutureUsage,
    CreateCheckoutSessionPaymentMethodTypes, ExpireCheckoutSession, ProductData,
    RetrieveCheckoutSession,
};
use stripe_connect::account::{
    CreateAccount, CreateAccountBusinessProfile, CreateAccountCapabilities,
    CreateAccountCapabilitiesCardPayments, CreateAccountCapabilitiesTransfers,
    CreateAccountSettings, CreateAccountSettingsPayouts, CreateAccountSettingsPayoutsSchedule,
    CreateAccountSettingsPayoutsScheduleInterval, CreateAccountSettingsPayoutsScheduleWeeklyAnchor,
    CreateAccountType, ListAccount, RetrieveAccount, RetrieveForMyAccountAccount,
};
use stripe_connect::account_link::{CreateAccountLink, CreateAccountLinkType};
use stripe_core::customer::CreateCustomer;
use stripe_core::payment_intent::{CancelPaymentIntent, CreatePaymentIntent};
use stripe_shared::{
    CheckoutSessionMode, CheckoutSessionStatus, PaymentIntentCaptureMethod,
    PaymentIntentSetupFutureUsage, PaymentIntentStatus,
};
use time::OffsetDateTime;

use crate::rail::{
    Gateway, StripeRail, capture_before, card_fingerprint, charge_reference, charge_risk,
    instrument_digest, instrument_reference, map_error, payer_reference, positive_minor, strategy,
    stripe_currency, without_keys,
};
use crate::webhook;

/// The contract's six words for a Stripe status. A status this build does not know lands in
/// `Failed { unmapped }` and is parked by the handler, never guessed.
fn map_status(status: &PaymentIntentStatus) -> InspectedStatus {
    match status {
        PaymentIntentStatus::RequiresPaymentMethod
        | PaymentIntentStatus::RequiresConfirmation
        | PaymentIntentStatus::RequiresAction => InspectedStatus::AwaitingPayer,
        PaymentIntentStatus::Processing => InspectedStatus::Processing,
        PaymentIntentStatus::RequiresCapture => InspectedStatus::Held,
        PaymentIntentStatus::Succeeded => InspectedStatus::Captured,
        PaymentIntentStatus::Canceled => InspectedStatus::Cancelled,
        // `Unknown(_)` today, and whatever the non-exhaustive enum grows tomorrow: neither is
        // held nor captured until somebody reads what it means.
        other => InspectedStatus::Failed {
            reason: format!("unmapped:{}", other.as_str()),
        },
    }
}

fn metadata_map(request: &std::collections::BTreeMap<String, String>) -> HashMap<String, String> {
    request
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

impl StripeRail {
    fn inspected_from(
        &self,
        gateway: &Gateway,
        intent: &stripe_shared::PaymentIntent,
    ) -> Inspected {
        let status = map_status(&intent.status);
        let currency = ever_now_core::Currency::Usd;
        let capture_reference = if matches!(status, InspectedStatus::Captured) {
            charge_reference(intent)
                .ok()
                .map(|charge| RailRef::new(self.rail_key().clone(), charge))
        } else {
            None
        };
        Inspected {
            reference: RailRef::new(self.rail_key().clone(), intent.id.to_string()),
            expires_at: if matches!(status, InspectedStatus::Held) {
                capture_before(intent)
            } else {
                None
            },
            status,
            amount: Money::from_minor(intent.amount, currency),
            instrument: instrument_reference(self.rail_key(), intent),
            // The DIGEST, never Stripe's own string. The raw fingerprint is read here and dies
            // here: it is a reusable provider identifier, FR-043 forbids storing one, and the
            // narrowest place to stop it travelling is the boundary where it is produced. Past
            // this line nothing in the product — no contract type, no row, no log, no JSON — has
            // ever held it.
            //
            // `None` when the deployment configured no pepper. That is UNKNOWN, and the linkage
            // rule already treats unknown as neither a match nor a distinctness; storing the raw
            // value instead would pass every test here and break the one requirement this exists
            // for.
            instrument_identity: gateway
                .linkage_pepper
                .as_deref()
                .zip(card_fingerprint(intent))
                .map(|(pepper, fingerprint)| instrument_digest(pepper, &fingerprint)),
            risk: charge_risk(intent),
            payer: payer_reference(self.rail_key(), intent),
            payer_contact: intent.receipt_email.clone(),
            capture_reference,
            metadata: intent
                .metadata
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        }
    }

    /// Resolves or creates the customer a payment runs under.
    async fn customer_for(
        &self,
        gateway: &Gateway,
        payer: Option<&RailRef>,
        contact: &str,
        entity: &PlatformEntity,
    ) -> Result<String, RailError> {
        if let Some(payer) = payer {
            return Ok(self.own_reference(payer, "payer")?.to_owned());
        }
        let customer = CreateCustomer::new()
            .email(contact.to_owned())
            .metadata(HashMap::from([("entity".to_owned(), entity.to_string())]))
            .send(&gateway.client)
            .await
            .map_err(|error| map_error("create customer", error))?;
        Ok(customer.id.to_string())
    }

    async fn inspect_session(
        &self,
        gateway: &Gateway,
        session_id: &str,
    ) -> Result<Inspected, RailError> {
        let session = RetrieveCheckoutSession::new(session_id)
            .send(&gateway.client)
            .await
            .map_err(|error| map_error("inspect hosted session", error))?;
        if let Some(intent) = session.payment_intent.as_ref() {
            let intent_id = match intent {
                stripe_types::Expandable::Id(id) => id.to_string(),
                stripe_types::Expandable::Object(intent) => intent.id.to_string(),
            };
            let intent = self.retrieve_intent(gateway, &intent_id, "inspect").await?;
            return Ok(self.inspected_from(gateway, &intent));
        }
        // No payment yet: the page is open (awaiting the payer) or expired (cancelled).
        let status = match session.status {
            Some(CheckoutSessionStatus::Expired) => InspectedStatus::Cancelled,
            _ => InspectedStatus::AwaitingPayer,
        };
        Ok(Inspected {
            reference: RailRef::new(self.rail_key().clone(), session_id),
            status,
            amount: Money::from_minor(
                session.amount_total.unwrap_or(0),
                ever_now_core::Currency::Usd,
            ),
            // No payment yet, so no card: there is nothing to be unknown ABOUT.
            instrument: None,
            instrument_identity: None,
            risk: None,
            payer: session.customer.as_ref().map(|customer| {
                RailRef::new(
                    self.rail_key().clone(),
                    match customer {
                        stripe_types::Expandable::Id(id) => id.to_string(),
                        stripe_types::Expandable::Object(customer) => customer.id.to_string(),
                    },
                )
            }),
            payer_contact: session
                .customer_details
                .as_ref()
                .and_then(|details| details.email.clone()),
            capture_reference: None,
            metadata: session
                .metadata
                .as_ref()
                .map(|map| {
                    map.iter()
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect()
                })
                .unwrap_or_default(),
            expires_at: None,
        })
    }
}

#[async_trait]
impl CheckoutRail for StripeRail {
    async fn prepare_intent(&self, request: PrepareIntent) -> Result<PreparedIntent, RailError> {
        let gateway = self.gateway(&request.entity)?;
        let minor = positive_minor(request.amount)?;
        let currency = stripe_currency(request.amount)?;
        let publishable = gateway
            .publishable_key
            .clone()
            .ok_or_else(|| RailError::Permanent {
                message: format!(
                    "entity `{}` has no publishable key configured; the browser cannot be handed \
                     a payment without one",
                    request.entity
                ),
            })?;
        let customer = self
            .customer_for(
                gateway,
                request.payer.as_ref(),
                &request.payer_contact,
                &request.entity,
            )
            .await?;

        let mut create = CreatePaymentIntent::new(minor, currency)
            .customer(customer.clone())
            .payment_method_types(vec!["card".to_owned()])
            .capture_method(match request.capture {
                CaptureMode::Deferred => PaymentIntentCaptureMethod::Manual,
                CaptureMode::Immediate => PaymentIntentCaptureMethod::Automatic,
            })
            .receipt_email(request.payer_contact.clone())
            .statement_descriptor_suffix(
                request
                    .descriptor_suffix
                    .clone()
                    .unwrap_or_else(|| gateway.statement_descriptor.clone()),
            )
            .metadata(metadata_map(&request.metadata));
        if request.save_instrument {
            create = create.setup_future_usage(PaymentIntentSetupFutureUsage::OffSession);
        }
        let intent = create
            .customize()
            .request_strategy(strategy(&request.idempotency_key)?)
            .send(&gateway.client)
            .await
            .map_err(|error| map_error("prepare payment", error))?;
        let client_secret = intent.client_secret.clone().ok_or_else(|| RailError::Permanent {
            message: format!(
                "payment intent `{}` came back with no client secret; nothing to hand the browser",
                intent.id
            ),
        })?;
        Ok(PreparedIntent {
            reference: RailRef::new(self.rail_key().clone(), intent.id.to_string()),
            browser_credential: Secret::new(client_secret),
            browser_key: publishable,
            mode: gateway.mode,
            payer: Some(RailRef::new(self.rail_key().clone(), customer)),
        })
    }

    async fn prepare_hosted(&self, request: PrepareHosted) -> Result<HostedSession, RailError> {
        let gateway = self.gateway(&request.entity)?;
        let minor = positive_minor(request.amount)?;
        let currency = stripe_currency(request.amount)?;
        let customer = self
            .customer_for(
                gateway,
                request.payer.as_ref(),
                &request.payer_contact,
                &request.entity,
            )
            .await?;

        let mut price = CreateCheckoutSessionLineItemsPriceData::new(currency);
        price.unit_amount = Some(minor);
        let mut product = ProductData::new(request.label.clone());
        product.description = None;
        price.product_data = Some(product);
        let mut line = CreateCheckoutSessionLineItems::new();
        line.price_data = Some(price);
        line.quantity = Some(1);

        let mut intent_data = CreateCheckoutSessionPaymentIntentData::new();
        intent_data.capture_method = Some(match request.capture {
            CaptureMode::Deferred => CreateCheckoutSessionPaymentIntentDataCaptureMethod::Manual,
            CaptureMode::Immediate => {
                CreateCheckoutSessionPaymentIntentDataCaptureMethod::Automatic
            }
        });
        intent_data.setup_future_usage =
            Some(CreateCheckoutSessionPaymentIntentDataSetupFutureUsage::OffSession);
        intent_data.metadata = Some(metadata_map(&request.metadata));
        intent_data.receipt_email = Some(request.payer_contact.clone());
        intent_data.statement_descriptor_suffix = Some(gateway.statement_descriptor.clone());

        let checkout_id = request
            .metadata
            .get("checkout_id")
            .cloned()
            .unwrap_or_default();
        let session = CreateCheckoutSession::new()
            .mode(CheckoutSessionMode::Payment)
            .customer(customer)
            .line_items(vec![line])
            .payment_method_types(vec![CreateCheckoutSessionPaymentMethodTypes::Card])
            .payment_intent_data(intent_data)
            .client_reference_id(checkout_id)
            .success_url(request.return_to.success.clone())
            .cancel_url(request.return_to.cancel.clone())
            .expires_at(request.expires_at.unix_timestamp())
            .metadata(metadata_map(&request.metadata))
            .customize()
            .request_strategy(strategy(&request.idempotency_key)?)
            .send(&gateway.client)
            .await
            .map_err(|error| map_error("prepare hosted page", error))?;
        let url = session.url.clone().ok_or_else(|| RailError::Permanent {
            message: format!("hosted session `{}` came back with no URL", session.id),
        })?;
        Ok(HostedSession {
            reference: RailRef::new(self.rail_key().clone(), session.id.to_string()),
            url,
            expires_at: OffsetDateTime::from_unix_timestamp(session.expires_at)
                .unwrap_or(request.expires_at),
        })
    }

    async fn inspect(
        &self,
        entity: &PlatformEntity,
        reference: &RailRef,
    ) -> Result<Inspected, RailError> {
        let gateway = self.gateway(entity)?;
        let id = self.own_reference(reference, "payment")?;
        if id.starts_with("cs_") {
            return self.inspect_session(gateway, id).await;
        }
        let intent = self.retrieve_intent(gateway, id, "inspect").await?;
        Ok(self.inspected_from(gateway, &intent))
    }

    async fn void(
        &self,
        entity: &PlatformEntity,
        reference: &RailRef,
    ) -> Result<VoidOutcome, RailError> {
        let gateway = self.gateway(entity)?;
        let id = self.own_reference(reference, "payment")?;
        if id.starts_with("cs_") {
            // A hosted page is expired, never cancelled; the payment it may have produced is
            // judged by its own status on the next inspect.
            let current = self.inspect_session(gateway, id).await?;
            return Ok(match current.status {
                InspectedStatus::AwaitingPayer => {
                    ExpireCheckoutSession::new(id)
                        .send(&gateway.client)
                        .await
                        .map_err(|error| map_error("expire hosted page", error))?;
                    VoidOutcome::Voided
                }
                InspectedStatus::Cancelled => VoidOutcome::Voided,
                status => VoidOutcome::Refused { status },
            });
        }
        // Inspect first: Stripe WILL cancel a `requires_capture` intent, and cancelling a hold the
        // caller may already have booked against is the one thing `void` must never do. The gap
        // between this read and the cancel is the caller's to close (it moves the checkout out of
        // `pending` before calling here, so a payment confirmed in the gap is caught by the
        // booking path's own read-back).
        let intent = self.retrieve_intent(gateway, id, "void").await?;
        match map_status(&intent.status) {
            InspectedStatus::AwaitingPayer | InspectedStatus::Failed { .. } => {}
            InspectedStatus::Cancelled => return Ok(VoidOutcome::Voided),
            status => return Ok(VoidOutcome::Refused { status }),
        }
        match CancelPaymentIntent::new(id).send(&gateway.client).await {
            Ok(_) => Ok(VoidOutcome::Voided),
            Err(error) => {
                // Already cancelled by the rail in the meantime is success; anything else is
                // re-read so the answer is the rail's, never the error text's.
                let current = self.retrieve_intent(gateway, id, "void").await?;
                match map_status(&current.status) {
                    InspectedStatus::Cancelled => Ok(VoidOutcome::Voided),
                    InspectedStatus::Held
                    | InspectedStatus::Captured
                    | InspectedStatus::Processing => Ok(VoidOutcome::Refused {
                        status: map_status(&current.status),
                    }),
                    _ => Err(map_error("void", error)),
                }
            }
        }
    }

    fn verify_notification(
        &self,
        entity: &PlatformEntity,
        audience: NotificationAudience,
        headers: &[(String, String)],
        body: &[u8],
        now: OffsetDateTime,
    ) -> Result<Notification, NotificationError> {
        let gateway = self
            .gateway(entity)
            .map_err(|_| NotificationError::NotConfigured {
                entity: entity.to_string(),
                audience,
            })?;
        let secret = match audience {
            NotificationAudience::Platform => gateway.webhook_secret.as_deref(),
            NotificationAudience::Payees => gateway.connect_webhook_secret.as_deref(),
        }
        .ok_or_else(|| NotificationError::NotConfigured {
            entity: entity.to_string(),
            audience,
        })?;
        let header = headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("stripe-signature"))
            .map(|(_, value)| value.as_str());
        webhook::verify_signature(secret, header, body, now)?;
        webhook::route(self.rail_key(), body, now)
    }

    async fn onboard_payee(&self, request: OnboardPayee) -> Result<OnboardingLink, RailError> {
        let gateway = self.gateway(&request.entity)?;
        if !gateway
            .payout_countries
            .iter()
            .any(|code| code == &request.country)
        {
            // "outside the payout regions" is the phrase `ever_now_checkout::payouts` tells a
            // country's refusal by (its `OUTSIDE_PAYOUT_REGIONS`): keep it whole.
            return Err(RailError::Permanent {
                message: format!(
                    "`{}` is outside the payout regions entity `{}` can pay sellers out in \
                     (D72 §2.3); a payout that cannot be made must not be promised",
                    request.country, request.entity
                ),
            });
        }
        // Whether THIS call creates the account: a failure after that leaves one at Stripe that
        // nothing here records, and the error has to say so.
        let created = request.position.is_none();
        let position = if let Some(position) = request.position.as_ref() {
            self.own_reference(position, "payee position")?.to_owned()
        } else {
            let capabilities = express_capabilities();
            let mut profile = CreateAccountBusinessProfile::new();
            profile.url = Some(request.profile_url.clone());
            let mut schedule = CreateAccountSettingsPayoutsSchedule::new();
            schedule.interval = Some(CreateAccountSettingsPayoutsScheduleInterval::Weekly);
            // Stripe REFUSES a weekly schedule with no anchor ("Must provide weekly_anchor or
            // weekly_payout_days if interval is weekly"), so without this no seller could create
            // a receiving position at all. Friday is a deliberate, boring choice: it puts the
            // payout at the end of the working week, and D55's batched-weekly default only ever
            // cared that it is free and predictable, not which day it lands on.
            schedule.weekly_anchor = Some(CreateAccountSettingsPayoutsScheduleWeeklyAnchor::Friday);
            let mut payouts = CreateAccountSettingsPayouts::new();
            payouts.schedule = Some(schedule);
            let mut settings = CreateAccountSettings::new();
            settings.payouts = Some(payouts);
            let account = CreateAccount::new()
                .type_(CreateAccountType::Express)
                .country(request.country.clone())
                .email(request.contact.clone())
                .capabilities(capabilities)
                .business_profile(profile)
                .settings(settings)
                .metadata(HashMap::from([
                    ("account_id".to_owned(), request.account.to_string()),
                    ("entity".to_owned(), request.entity.to_string()),
                ]))
                .customize()
                .request_strategy(strategy(&request.idempotency_key)?)
                .send(&gateway.client)
                .await
                .map_err(|error| onboarding_error("create express account", error))?;
            account.id.to_string()
        };
        let link =
            CreateAccountLink::new(position.clone(), CreateAccountLinkType::AccountOnboarding)
                .return_url(request.return_to.success.clone())
                .refresh_url(request.return_to.cancel.clone())
                .send(&gateway.client)
                .await
                .map_err(|error| {
                    let error = onboarding_error("create account link", error);
                    if created {
                        naming_the_account(error, &position)
                    } else {
                        error
                    }
                })?;
        Ok(OnboardingLink {
            position: RailRef::new(self.rail_key().clone(), position),
            url: link.url,
            expires_at: OffsetDateTime::from_unix_timestamp(link.expires_at)
                .unwrap_or_else(|_| OffsetDateTime::now_utc()),
        })
    }

    async fn payee_standing(
        &self,
        entity: &PlatformEntity,
        position: &RailRef,
    ) -> Result<PayeeStanding, RailError> {
        let gateway = self.gateway(entity)?;
        let id = self.own_reference(position, "payee position")?;
        let account = RetrieveAccount::new(id)
            .send(&gateway.client)
            .await
            .map_err(|error| map_error("read express account", error))?;
        let requirements = account.requirements.as_ref();
        Ok(PayeeStanding {
            position: position.clone(),
            can_receive: account.payouts_enabled.unwrap_or(false),
            onboarding_complete: account.details_submitted.unwrap_or(false),
            blocked_reason: requirements
                .and_then(|r| r.disabled_reason.as_ref())
                .map(|reason| reason.as_str().to_owned()),
            outstanding: requirements
                .and_then(|r| r.currently_due.clone())
                .unwrap_or_default(),
        })
    }

    /// Reads, and no write: the platform's own account, which says whether Stripe accepts this
    /// key at all; the first of its connected accounts; and, when it has none, an account id that
    /// is nobody's.
    ///
    /// The third read is the one that answers the question an operator has before onboarding the
    /// first payee. Stripe has no field that says "this account has signed up for Connect", and
    /// the list of connected accounts is empty for a platform with none yet and for an account
    /// that is no platform alike. But reading ANOTHER account is something only a platform may
    /// do, and Stripe refuses it to anybody else with `platform_account_required` — the same
    /// refusal, for the same reason, that creating the first payee would get — before it looks
    /// the id up. Nothing is created by asking: the id names no account.
    ///
    /// Each read is first sorted into an answer or no answer ([`Read`], [`connect_check`]). A
    /// timeout, a connection that failed, a 429, a 5xx and a body that did not parse are Stripe
    /// NOT answering, and none of them is ever reported as Stripe saying no — or yes.
    async fn payee_readiness(&self, entity: &PlatformEntity) -> PayeeReadiness {
        let mode = self.mode(entity);
        let gateway = match self.gateway(entity) {
            Ok(gateway) => gateway,
            Err(error) => {
                return PayeeReadiness {
                    mode,
                    can_onboard: Some(false),
                    detail: format!(
                        "this process holds no Stripe key for the entity, so Stripe was not asked ({error})"
                    ),
                };
            }
        };
        let own = Read::of(
            RetrieveForMyAccountAccount::new()
                .send(&gateway.client)
                .await
                .map(|_| ()),
        );
        if !matches!(own, Read::Answered(())) {
            return readiness_from(mode, own, Read::Answered(0), ConnectCheck::NotAsked);
        }
        let connected = Read::of(
            ListAccount::new()
                .limit(1)
                .send(&gateway.client)
                .await
                .map(|list| list.data.len()),
        );
        let connect = if matches!(connected, Read::Answered(0)) {
            connect_check(
                RetrieveAccount::new(NOBODYS_ACCOUNT)
                    .send(&gateway.client)
                    .await
                    .map(|_| ())
                    .map_err(|error| Reply::of(&error)),
            )
        } else {
            ConnectCheck::NotAsked
        };
        readiness_from(mode, own, connected, connect)
    }
}

/// The capabilities every payee's Express account is created with: `card_payments` AND
/// `transfers`.
///
/// This rail only ever needs `transfers` — Ever Now charges the buyer on its own account and
/// moves the seller's share with a `source_transaction` transfer, never `on_behalf_of` — but
/// asking for `transfers` alone is refused for some countries. Stripe, "Account capabilities",
/// § Transfers (<https://docs.stripe.com/connect/account-capabilities#transfers>): *"Depending on
/// your platform's country and the connected account's country, the `full` service agreement
/// might not support an account that has only the `transfers` capability. In that case, use the
/// recipient service agreement for the account, or also request the `card_payments` capability.
/// Otherwise, requesting `transfers` without `card_payments` returns an error."* For an account in
/// the US it does: *"You cannot request the `transfers` capability without the `card_payments`
/// capability for accounts in US."*
///
/// The recipient agreement is not the way out for this product. Stripe, "Connect cross-border
/// payouts", § Limitations (<https://docs.stripe.com/connect/cross-border-payouts#limitations>):
/// *"You can't make cross-border payouts to connected accounts under a recipient service
/// agreement."* The launch entity is in Bulgaria (D66), so every seller in the US, the UK, Canada
/// or Switzerland is a cross-border payee and, on that agreement, could be onboarded and never
/// paid. Asking for both capabilities under the default `full` agreement is the one request that
/// is valid in every country `payout_countries` lists, and it keeps the same funds flow (separate
/// charges and transfers without `on_behalf_of`, which that page lists as supported cross-border).
///
/// What it costs: Stripe's hosted onboarding asks the seller for what `card_payments` needs as
/// well, and Stripe disables both capabilities while either is inactive — which `payee_standing`
/// already reports, because it reads `payouts_enabled` and the requirements, not a capability.
fn express_capabilities() -> CreateAccountCapabilities {
    let mut card_payments = CreateAccountCapabilitiesCardPayments::new();
    card_payments.requested = Some(true);
    let mut transfers = CreateAccountCapabilitiesTransfers::new();
    transfers.requested = Some(true);
    let mut capabilities = CreateAccountCapabilities::new();
    capabilities.card_payments = Some(card_payments);
    capabilities.transfers = Some(transfers);
    capabilities
}

/// [`map_error`] for the two calls that onboard a payee, with one difference: an answer that
/// could not be read is not a refusal.
///
/// Stripe answered — so the account may exist — and this process could not parse what it said.
/// The outcome is unknown, which is what `Retryable` says: the same request made again carries
/// the same idempotency key and is given the same account. Reported as a refusal, it would let a
/// caller say "refused, nothing happened" about a call that may have created an account.
fn onboarding_error(what: &str, error: stripe::StripeError) -> RailError {
    match error {
        stripe::StripeError::JSONDeserialize(why) => RailError::Retryable {
            message: format!(
                "{what}: Stripe answered and the answer could not be read ({}); whether the call took effect at Stripe is not known",
                without_keys(&why)
            ),
        },
        other => map_error(what, other),
    }
}

/// `error`, saying that `account` exists at Stripe although the call that created it failed.
///
/// The account is created first and its onboarding link second, and only a call that returns
/// both is recorded by the caller. So a failure of the second step leaves an account at Stripe
/// that no row here names: the one thing the caller cannot find out for itself, and must be told.
fn naming_the_account(error: RailError, account: &str) -> RailError {
    let left = format!(
        "; the Express account `{account}` was created at Stripe by this call and is recorded nowhere here"
    );
    match error {
        RailError::Declined { reason } => RailError::Declined {
            reason: reason + &left,
        },
        RailError::Retryable { message } => RailError::Retryable {
            message: message + &left,
        },
        RailError::Permanent { message } => RailError::Permanent {
            message: message + &left,
        },
        // A kind this build does not know: passed on as it is, rather than reworded blind.
        other => other,
    }
}

/// An account id that is well formed and is nobody's. Reading it creates nothing, and HOW Stripe
/// refuses the read says whether the key's own account is a Connect platform.
const NOBODYS_ACCOUNT: &str = "acct_1NoSuchAccountXXXXXX";

/// The code Stripe refuses with when an account that is not a Connect platform asks about
/// another account: "Only Stripe Connect platforms can work with other accounts."
const NOT_A_PLATFORM: &str = "platform_account_required";

/// The codes Stripe answers a read of nobody's account with once the asker is past the platform
/// check: it went and looked the account up, and found none this key may read. Only these, and a
/// 200, say "a platform"; every other answer says nothing about it.
const PAST_THE_PLATFORM_CHECK: [&str; 2] = ["account_invalid", "resource_missing"];

/// What Stripe sent back in place of a 200, reduced to what an answer about the rail can depend
/// on — and to nothing of Stripe's own types, so every case has a test with no network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Reply {
    /// Stripe answered, with an error of its own.
    Api {
        /// The HTTP status.
        status: u16,
        /// Stripe's error code; empty when it gave none (a key it does not know gets none).
        code: String,
        /// Stripe's sentence, with anything shaped like a key withheld.
        message: String,
    },
    /// Nothing of Stripe's came back: a timeout, a connection that failed, a body that did not
    /// parse, a request that could not be made.
    Silent(String),
}

impl Reply {
    /// What `error` is, as far as an answer about the rail is concerned.
    pub(crate) fn of(error: &stripe::StripeError) -> Self {
        match error {
            stripe::StripeError::Stripe(api, status) => Self::api(
                *status,
                api.code.as_ref().map_or("", |code| code.as_str()),
                api.message.as_deref().unwrap_or_default(),
            ),
            stripe::StripeError::Timeout => Self::Silent("the request timed out".to_owned()),
            stripe::StripeError::ClientError(why) => Self::Silent(format!(
                "the request did not reach Stripe: {}",
                without_keys(why)
            )),
            stripe::StripeError::JSONDeserialize(why) => Self::Silent(format!(
                "Stripe's answer could not be read: {}",
                without_keys(why)
            )),
            stripe::StripeError::ConfigError(why) => Self::Silent(format!(
                "the request could not be made: {}",
                without_keys(why)
            )),
        }
    }

    /// An error of Stripe's own, as it arrived.
    pub(crate) fn api(status: u16, code: &str, message: &str) -> Self {
        Self::Api {
            status,
            code: code.to_owned(),
            message: without_keys(message),
        }
    }

    /// Whether Stripe said something that asking again would reproduce. A 429 and a 5xx are
    /// Stripe failing to answer, and that is not an answer.
    fn is_an_answer(&self) -> bool {
        matches!(self, Self::Api { status, .. } if *status != 429 && *status < 500)
    }

    /// For the operator: Stripe's code when it gave one, else its sentence; always the status.
    fn named(&self) -> String {
        match self {
            Self::Api {
                status,
                code,
                message,
            } if code.is_empty() && message.is_empty() => {
                format!("HTTP {status}, with no detail")
            }
            Self::Api {
                status,
                code,
                message,
            } if code.is_empty() => format!("HTTP {status}: {message}"),
            Self::Api { status, code, .. } => format!("`{code}`, HTTP {status}"),
            Self::Silent(why) => why.clone(),
        }
    }
}

/// What one of the two reads that need nothing but the key came back with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Read<T> {
    /// A 200, and what it carried.
    Answered(T),
    /// Stripe said no, and would say it again.
    Refused(String),
    /// No answer. Nothing is known, and "no" would be a guess.
    Silent(String),
}

impl<T> Read<T> {
    fn of(result: Result<T, stripe::StripeError>) -> Self {
        match result {
            Ok(value) => Self::Answered(value),
            Err(error) => Self::from_reply(&Reply::of(&error)),
        }
    }

    /// A refusal when Stripe answered, and no answer when it did not.
    pub(crate) fn from_reply(reply: &Reply) -> Self {
        if reply.is_an_answer() {
            Self::Refused(reply.named())
        } else {
            Self::Silent(reply.named())
        }
    }
}

/// What reading an account that is nobody's said about the key's own account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ConnectCheck {
    /// The read was not made: the key was refused, or a connected account already answers it.
    NotAsked,
    /// Stripe refused with [`NOT_A_PLATFORM`]; the message is Stripe's own.
    NotAPlatform(String),
    /// Stripe got past the platform check: it answered with this (a 200, or one of
    /// [`PAST_THE_PLATFORM_CHECK`]).
    Platform(String),
    /// The read settled nothing: no answer came back, or one that says nothing about Connect.
    Unanswered(String),
}

/// What the read of nobody's account means. `Ok` is a 200.
///
/// Three answers say something: the refusal a non-platform gets, and the two a platform gets (a
/// 200, or "no such account for this key"). Everything else — a 429, a 5xx, a timeout, a refusal
/// with any other code — says nothing about Connect, and is reported as exactly that.
///
/// Decided by the status first and the code second. A 429 or a 5xx is Stripe failing to answer,
/// and whatever code rides on it is not read: not as "a platform", and not as "not a platform".
pub(crate) fn connect_check(read: Result<(), Reply>) -> ConnectCheck {
    let reply = match read {
        // An account under an id that is nobody's: Stripe let this key read it, so the key's
        // account is a platform.
        Ok(()) => return ConnectCheck::Platform("an account".to_owned()),
        Err(reply) => reply,
    };
    if !reply.is_an_answer() {
        return ConnectCheck::Unanswered(reply.named());
    }
    match &reply {
        Reply::Api { code, message, .. } if code == NOT_A_PLATFORM => {
            ConnectCheck::NotAPlatform(if message.is_empty() {
                code.clone()
            } else {
                message.clone()
            })
        }
        Reply::Api { code, .. } if PAST_THE_PLATFORM_CHECK.contains(&code.as_str()) => {
            ConnectCheck::Platform(format!("`{code}`"))
        }
        _ => ConnectCheck::Unanswered(reply.named()),
    }
}

/// What is true of every answer that leaves creating a payee unproven: the run that tries is the
/// one that shows it, and a refusal there writes nothing to the database.
const FIRST_ONBOARDING: &str = "The first onboarding is what shows whether it can create one; if Stripe refuses, its own message is printed and nothing is written to the database";

/// What is true of every read that got no answer: asking again costs nothing.
const ASK_AGAIN: &str = "Nothing was written and nothing was created: ask again";

/// What the reads of [`StripeRail::payee_readiness`] mean, as a sentence an operator can act on.
/// Pure, so each answer Stripe can give has a test that needs no network.
///
/// `own` is the read of the platform's own account; `connected` is how many connected accounts
/// the first page of the list held; `connect` is what the read of nobody's account said, when it
/// was made. A refusal carries Stripe's code or sentence, never the key.
///
/// The answer is `Some(false)` only where Stripe itself said no. A read that got no answer
/// leaves it `None`: an unreachable Stripe is not a key Stripe refused.
pub(crate) fn readiness_from(
    mode: Option<RailMode>,
    own: Read<()>,
    connected: Read<usize>,
    connect: ConnectCheck,
) -> PayeeReadiness {
    let (can_onboard, detail) = match (own, connected, connect) {
        (Read::Refused(why), _, _) => (
            Some(false),
            format!("Stripe did not accept this key on a read ({why})"),
        ),
        (Read::Silent(why), _, _) => (
            None,
            format!("Stripe gave no answer to the read of the key's own account ({why}), so nothing is known yet: not whether it accepts the key, and not whether the account can create a payee. {ASK_AGAIN}"),
        ),
        (Read::Answered(()), Read::Refused(why), _) => (
            Some(false),
            format!("Stripe accepted the key and refused to list connected accounts ({why}); a platform that cannot list them cannot create one"),
        ),
        (Read::Answered(()), Read::Silent(why), _) => (
            None,
            format!("Stripe accepted the key, and gave no answer to the list of connected accounts ({why}), so whether the account can create a payee is not known. {ASK_AGAIN}"),
        ),
        (Read::Answered(()), Read::Answered(0), ConnectCheck::NotAPlatform(stripe_says)) => (
            Some(false),
            format!("Stripe accepted the key, and this Stripe account has not signed up for Connect, so it cannot create a payee: onboarding one will be refused. Stripe's answer to a read of another account: {stripe_says:?} Sign the account up for Connect in the Stripe dashboard, then run this again"),
        ),
        (Read::Answered(()), Read::Answered(0), ConnectCheck::Platform(answer)) => (
            None,
            format!("Stripe accepted the key, and the account passes Stripe's Connect check (a read of another account was answered with {answer}, not with the refusal non-platforms get). It has no connected account yet. {FIRST_ONBOARDING}"),
        ),
        (Read::Answered(()), Read::Answered(0), ConnectCheck::Unanswered(why)) => (
            None,
            format!("Stripe accepted the key. The platform has no connected account yet, and the read that says whether it has signed up for Connect settled nothing ({why}). {FIRST_ONBOARDING}"),
        ),
        (Read::Answered(()), Read::Answered(0), ConnectCheck::NotAsked) => (
            None,
            format!("Stripe accepted the key. The platform has no connected account yet, and whether it has signed up for Connect was not read. {FIRST_ONBOARDING}"),
        ),
        (Read::Answered(()), Read::Answered(_), _) => (
            Some(true),
            "Stripe accepted the key, and the platform already has a connected account: it has signed up for Connect".to_owned(),
        ),
    };
    PayeeReadiness {
        mode,
        can_onboard,
        detail,
    }
}

#[cfg(test)]
mod tests {
    use ever_now_payments_api::{InspectedStatus, RailError, RailMode};
    use stripe_shared::{ApiErrors, ApiErrorsType, PaymentIntentStatus};

    use super::{
        ConnectCheck, Read, Reply, connect_check, express_capabilities, map_status,
        naming_the_account, onboarding_error, readiness_from,
    };

    /// Stripe's sentence for a key it does not know, as it really arrives: no code, a 401, and
    /// the key quoted back, masked to its prefix and its last four characters.
    const UNKNOWN_KEY: &str = "Invalid API Key provided: sk_test_**************************WXYZ";

    /// Each thing the reads can say, and what an operator is told: yes only on evidence, no on a
    /// refusal — the Connect one by name, with Stripe's own words — and "not proven", never a
    /// guess, when no read can say.
    #[test]
    fn readiness_is_yes_on_evidence_no_on_a_refusal_and_unproven_when_no_read_can_say() {
        let test = Some(RailMode::Test);
        let yes = || Read::Answered(());
        let proven = readiness_from(test, yes(), Read::Answered(1), ConnectCheck::NotAsked);
        assert_eq!(proven.can_onboard, Some(true));
        assert_eq!(proven.mode, test);
        assert!(proven.detail.contains("already has a connected account"));

        // The case the first run on dev met: no Connect. Named, with Stripe's sentence whole.
        let stripe_says = "Only Stripe Connect platforms can work with other accounts. If you need to setup a Stripe Connect platform, you can do so at https://dashboard.stripe.com/account/applications/settings.";
        let no_connect = readiness_from(
            test,
            yes(),
            Read::Answered(0),
            ConnectCheck::NotAPlatform(stripe_says.to_owned()),
        );
        assert_eq!(no_connect.can_onboard, Some(false));
        assert!(no_connect.detail.contains("has not signed up for Connect"));
        assert!(
            no_connect.detail.contains(stripe_says),
            "{}",
            no_connect.detail
        );
        assert!(no_connect.detail.contains("onboarding one will be refused"));

        // A platform with no payee yet: the check passed, and creating one is still unproven.
        let platform = readiness_from(
            test,
            yes(),
            Read::Answered(0),
            ConnectCheck::Platform("`account_invalid`".to_owned()),
        );
        assert_eq!(platform.can_onboard, None);
        assert!(platform.detail.contains("passes Stripe's Connect check"));
        assert!(platform.detail.contains("`account_invalid`"));
        assert!(
            platform
                .detail
                .contains("nothing is written to the database")
        );

        for unread in [
            ConnectCheck::Unanswered("`rate_limit`, HTTP 429".to_owned()),
            ConnectCheck::NotAsked,
        ] {
            let unproven = readiness_from(test, yes(), Read::Answered(0), unread);
            assert_eq!(unproven.can_onboard, None);
            assert!(unproven.detail.contains("no connected account yet"));
            assert!(
                unproven
                    .detail
                    .contains("nothing is written to the database")
            );
            // It does not claim the check passed: nothing said so.
            assert!(
                !unproven.detail.contains("passes Stripe's Connect check"),
                "{}",
                unproven.detail
            );
        }

        let refused_list = readiness_from(
            test,
            yes(),
            Read::Refused("`platform_api_key_expired`, HTTP 401".to_owned()),
            ConnectCheck::NotAsked,
        );
        assert_eq!(refused_list.can_onboard, Some(false));
        assert!(
            refused_list
                .detail
                .contains("refused to list connected accounts")
        );

        // A refused key outranks everything else that was or was not read.
        let bad_key = readiness_from(
            None,
            Read::Refused("`api_key_expired`, HTTP 401".to_owned()),
            Read::Answered(7),
            ConnectCheck::Platform("x".to_owned()),
        );
        assert_eq!(bad_key.can_onboard, Some(false));
        assert!(bad_key.detail.contains("did not accept this key"));
        assert!(bad_key.detail.contains("api_key_expired"));
    }

    /// A read that got no answer is not a "no". Stripe being unreachable, throttling or failing
    /// says nothing about the key or the account, and the operator is told exactly that.
    #[test]
    fn a_read_that_got_no_answer_is_unproven_and_never_a_refusal() {
        let test = Some(RailMode::Test);
        let silent = "the request did not reach Stripe: dns error";
        let own = readiness_from(
            test,
            Read::Silent(silent.to_owned()),
            Read::Answered(0),
            ConnectCheck::NotAsked,
        );
        assert_eq!(own.can_onboard, None, "{}", own.detail);
        assert!(own.detail.contains("gave no answer"), "{}", own.detail);
        assert!(own.detail.contains(silent));
        assert!(!own.detail.contains("did not accept"), "{}", own.detail);
        assert!(own.detail.contains("ask again"));

        let list = readiness_from(
            test,
            Read::Answered(()),
            Read::Silent("the request timed out".to_owned()),
            ConnectCheck::NotAsked,
        );
        assert_eq!(list.can_onboard, None, "{}", list.detail);
        assert!(list.detail.contains("Stripe accepted the key"));
        assert!(list.detail.contains("gave no answer to the list"));
        assert!(!list.detail.contains("refused"), "{}", list.detail);
    }

    /// Stripe's errors, sorted into "Stripe said no" and "Stripe did not answer" before anything
    /// is concluded from them. The cases are the ones the SDK can hand back.
    #[test]
    fn only_an_answer_of_stripes_own_is_a_refusal() {
        // Nothing came back at all.
        for (error, says) in [
            (stripe::StripeError::Timeout, "timed out"),
            (
                stripe::StripeError::ClientError("dns error: no such host".to_owned()),
                "did not reach Stripe: dns error: no such host",
            ),
            (
                stripe::StripeError::JSONDeserialize("expected value at line 1".to_owned()),
                "could not be read",
            ),
            (
                stripe::StripeError::ConfigError("bad header".to_owned()),
                "could not be made",
            ),
        ] {
            let reply = Reply::of(&error);
            assert!(
                matches!(reply, Reply::Silent(_)),
                "{error:?} gave {reply:?}"
            );
            let read = Read::<()>::from_reply(&reply);
            assert!(
                matches!(&read, Read::Silent(why) if why.contains(says)),
                "{error:?} gave {read:?}"
            );
        }

        // Stripe answered, and the answer is that it could not answer.
        for (status, code) in [
            (429, "rate_limit"),
            (500, ""),
            (502, ""),
            (503, "api_error"),
        ] {
            let read = Read::<()>::from_reply(&Reply::api(status, code, "try again later"));
            assert!(
                matches!(read, Read::Silent(_)),
                "{status}/{code} gave {read:?}"
            );
        }

        // Stripe said no, and would again.
        let expired = Read::<()>::from_reply(&Reply::api(
            401,
            "api_key_expired",
            "Expired API Key provided",
        ));
        assert_eq!(
            expired,
            Read::Refused("`api_key_expired`, HTTP 401".to_owned())
        );
        // A key Stripe does not know has no code, so the sentence is what names the refusal —
        // and Stripe's sentence quotes the key back, masked. It is not repeated.
        let unknown = Read::<()>::from_reply(&Reply::api(401, "", UNKNOWN_KEY));
        assert_eq!(
            unknown,
            Read::Refused("HTTP 401: Invalid API Key provided: [key withheld]".to_owned())
        );
        let bare = Read::<()>::from_reply(&Reply::api(403, "", ""));
        assert_eq!(bare, Read::Refused("HTTP 403, with no detail".to_owned()));
    }

    /// The SDK's own error type, through the same door: its code is read, and its message loses
    /// the key before it is kept anywhere.
    #[test]
    fn an_error_of_the_sdks_own_type_is_read_without_its_key() {
        let api = |code: Option<&str>, message: &str| {
            Box::new(ApiErrors {
                advice_code: None,
                charge: None,
                code: code.map(|code| code.parse().expect("infallible")),
                decline_code: None,
                doc_url: None,
                message: Some(message.to_owned()),
                network_advice_code: None,
                network_decline_code: None,
                param: None,
                payment_intent: None,
                payment_method: None,
                payment_method_type: None,
                request_log_url: None,
                setup_intent: None,
                source: None,
                type_: ApiErrorsType::InvalidRequestError,
            })
        };
        let unknown = Reply::of(&stripe::StripeError::Stripe(api(None, UNKNOWN_KEY), 401));
        assert_eq!(
            unknown,
            Reply::Api {
                status: 401,
                code: String::new(),
                message: "Invalid API Key provided: [key withheld]".to_owned(),
            }
        );
        let no_access = "The provided key 'sk_test_**************************WXYZ' does not have access to account 'acct_1NoSuchAccountXXXXXX' (or that account does not exist). Application access may have been revoked.";
        let reply = Reply::of(&stripe::StripeError::Stripe(
            api(Some("account_invalid"), no_access),
            403,
        ));
        assert!(
            matches!(&reply, Reply::Api { status: 403, code, message }
                if code == "account_invalid" && !message.contains("WXYZ") && message.contains("[key withheld]")),
            "{reply:?}"
        );
        // And the general mapping every other call uses says the same refusal without the key.
        let mapped = super::map_error(
            "read the platform's own account",
            stripe::StripeError::Stripe(api(None, UNKNOWN_KEY), 401),
        )
        .to_string();
        assert!(mapped.contains("Invalid API Key provided"), "{mapped}");
        assert!(
            !mapped.contains("WXYZ") && !mapped.contains("sk_test_"),
            "{mapped}"
        );
    }

    /// The read of nobody's account says "a platform" on a 200 and on the two refusals a platform
    /// gets, "not a platform" on the one a non-platform gets, and nothing on anything else.
    #[test]
    fn the_connect_check_concludes_only_from_the_answers_that_are_about_connect() {
        assert_eq!(
            connect_check(Ok(())),
            ConnectCheck::Platform("an account".to_owned())
        );
        let stripe_says = "Only Stripe Connect platforms can work with other accounts.";
        assert_eq!(
            connect_check(Err(Reply::api(
                403,
                "platform_account_required",
                stripe_says
            ))),
            ConnectCheck::NotAPlatform(stripe_says.to_owned())
        );
        for (status, code) in [(403, "account_invalid"), (404, "resource_missing")] {
            assert_eq!(
                connect_check(Err(Reply::api(status, code, "no such account"))),
                ConnectCheck::Platform(format!("`{code}`")),
                "{status}/{code}"
            );
        }

        // None of these says anything about Connect, and none is taken as "a platform".
        for reply in [
            Reply::api(429, "rate_limit", "Too many requests"),
            Reply::api(500, "", "Something went wrong"),
            Reply::api(503, "", ""),
            // A platform's refusal code on a status that is Stripe failing: still no answer.
            Reply::api(502, "account_invalid", ""),
            // And the non-platform's code on one: not read either. A NO here would tell an
            // operator to go and sign up for Connect on the strength of a failed request.
            Reply::api(
                429,
                "platform_account_required",
                "Only Stripe Connect platforms can",
            ),
            Reply::api(503, "platform_account_required", ""),
            // An answer, about something else.
            Reply::api(403, "permission_denied", "This key may not read accounts"),
            Reply::api(401, "", UNKNOWN_KEY),
            Reply::Silent("the request timed out".to_owned()),
        ] {
            let check = connect_check(Err(reply.clone()));
            assert!(
                matches!(&check, ConnectCheck::Unanswered(why) if !why.contains("WXYZ")),
                "{reply:?} gave {check:?}"
            );
            let told = readiness_from(
                Some(RailMode::Test),
                Read::Answered(()),
                Read::Answered(0),
                check,
            );
            assert_eq!(told.can_onboard, None, "{reply:?}");
            assert!(
                told.detail.contains("settled nothing")
                    && !told.detail.contains("passes Stripe's Connect check"),
                "{reply:?}: {}",
                told.detail
            );
        }
    }

    /// An onboarding answer that could not be read is "outcome unknown", not "refused": the
    /// account may exist. Every other error keeps the meaning it has everywhere else.
    #[test]
    fn an_onboarding_answer_that_could_not_be_read_is_unknown_and_not_a_refusal() {
        let unread = onboarding_error(
            "create express account",
            stripe::StripeError::JSONDeserialize("missing field `id`".to_owned()),
        );
        assert!(
            matches!(&unread, RailError::Retryable { message }
                if message.contains("could not be read") && message.contains("not known")),
            "{unread:?}"
        );
        // The control: the general mapping calls the same thing permanent.
        assert!(matches!(
            super::map_error(
                "create express account",
                stripe::StripeError::JSONDeserialize("missing field `id`".to_owned()),
            ),
            RailError::Permanent { .. }
        ));
        assert!(matches!(
            onboarding_error("create account link", stripe::StripeError::Timeout),
            RailError::Retryable { .. }
        ));
    }

    /// An Express account is asked for `card_payments` AND `transfers`, and for nothing else.
    ///
    /// `transfers` alone is what Stripe refuses for an account in the US (see
    /// [`express_capabilities`]); the exact set is pinned so that a capability dropped, or one
    /// added that the seller would then be asked to verify for, fails here before it fails a
    /// seller.
    #[test]
    fn an_express_account_asks_for_card_payments_and_transfers_together() {
        let asked = serde_json::to_value(express_capabilities()).expect("serialises");
        assert_eq!(
            asked,
            serde_json::json!({
                "card_payments": { "requested": true },
                "transfers": { "requested": true },
            })
        );
        // The control: the request this replaces, `transfers` alone, is told apart.
        let mut transfers_only = express_capabilities();
        transfers_only.card_payments = None;
        assert_ne!(
            serde_json::to_value(transfers_only).expect("serialises"),
            asked
        );
    }

    /// A failure after the account was created says which account, whatever kind of failure.
    #[test]
    fn a_failure_after_the_account_was_created_names_the_account() {
        for error in [
            RailError::Permanent {
                message: "create account link: account_invalid".to_owned(),
            },
            RailError::Retryable {
                message: "create account link: request timed out".to_owned(),
            },
            RailError::Declined {
                reason: "create account link: declined".to_owned(),
            },
        ] {
            let retryable = error.is_retryable();
            let named = naming_the_account(error, "acct_1AbCdEf");
            assert_eq!(named.is_retryable(), retryable, "the kind is kept");
            let said = named.to_string();
            assert!(said.contains("create account link"), "{said}");
            assert!(
                said.contains("the Express account `acct_1AbCdEf` was created at Stripe by this call and is recorded nowhere here"),
                "{said}"
            );
        }
    }

    /// Every status Stripe can answer maps, and a status this build has never heard of lands in
    /// `Failed { unmapped }` — parked, never mistaken for held or captured.
    #[test]
    fn every_status_maps_and_an_unknown_one_is_unmapped_never_held() {
        assert_eq!(
            map_status(&PaymentIntentStatus::RequiresPaymentMethod),
            InspectedStatus::AwaitingPayer
        );
        assert_eq!(
            map_status(&PaymentIntentStatus::RequiresAction),
            InspectedStatus::AwaitingPayer
        );
        assert_eq!(
            map_status(&PaymentIntentStatus::Processing),
            InspectedStatus::Processing
        );
        assert_eq!(
            map_status(&PaymentIntentStatus::RequiresCapture),
            InspectedStatus::Held
        );
        assert_eq!(
            map_status(&PaymentIntentStatus::Succeeded),
            InspectedStatus::Captured
        );
        assert_eq!(
            map_status(&PaymentIntentStatus::Canceled),
            InspectedStatus::Cancelled
        );
        let invented = map_status(&PaymentIntentStatus::Unknown("requires_vibes".into()));
        assert!(
            matches!(invented, InspectedStatus::Failed { ref reason } if reason == "unmapped:requires_vibes"),
            "got {invented:?}"
        );
        assert_ne!(invented, InspectedStatus::Held);
        assert_ne!(invented, InspectedStatus::Captured);
    }
}
