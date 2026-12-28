// SPDX-License-Identifier: Apache-2.0
//! The payee idempotency key, against a rail that enforces Stripe's actual idempotency rules.
//!
//! # The failure this file exists for
//!
//! If `POST /v1/my/payouts/onboard` created the Express account under the key
//! `stripe:payee:{entity}:{account}` — the seller's identity, with nothing in it about what is
//! being asked — then:
//!
//! 1. Stripe refuses the create: *"You can only create new accounts if you've signed up for
//!    Connect"*. Nothing to do with this seller; the platform's own account is not set up.
//! 2. **Stripe saves that failure against the key**, which is documented behaviour — the stored
//!    result of an idempotent request is the status and body of the first attempt, success or
//!    failure, and it is kept for 24 hours.
//! 3. The seller tries again with a different country. Same key, different parameters, so Stripe
//!    answers *"Keys for idempotent requests can only be used with the same parameters"*.
//!
//! One refusal about the platform would poison every retry the seller could make, for a day.
//!
//! # Why the fake enforces the rule rather than merely recording calls
//!
//! A fake that only counted requests would pass a key that fixes nothing: "no `same
//! parameters` error" is an ABSENCE, and a rail that never produces that error satisfies it
//! trivially. So [`StripeLikeRail`] implements the rule — key bound to a parameter fingerprint,
//! failures cached exactly like successes, a mismatch answered with Stripe's own message — and
//! [`the_fake_rail_enforces_stripes_rule`] is the control proving it can produce the error the
//! other tests assert the absence of.
//!
//! The error strings are Stripe's, shaped the way `map_error` in the Stripe rail delivers them
//! (`"{what}: {message}"`), so what these tests match on is what production would actually see.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use ever_now_checkout::CheckoutDeps;
use ever_now_checkout::backend::{
    CheckoutBackend, DeliveryClaim, FakeBackend, GrantKind, GrantedPayee, PayeeRecord,
    PayerIdentity, PayerInstrument, RegisteredPayee, RevokeOutcome, RouteOutcome,
};
use ever_now_checkout::payouts::{OnboardRefusal, PAYEE_KIND, onboard, payee_idempotency_key};
use ever_now_core::{PlatformEntity, Rail, Result};
use ever_now_db::{PgPool, connect};
use ever_now_payments_api::{
    CheckoutRail, HostedSession, Inspected, Notification, NotificationAudience, NotificationError,
    OnboardPayee, OnboardingLink, PayeeStanding, PrepareHosted, PrepareIntent, PreparedIntent,
    RailError, RailRef, VoidOutcome,
};
use ever_now_plugin_host::MoneyScope;
use sqlx::PgConnection;
use time::OffsetDateTime;

/// Stripe's message when a key is replayed with different parameters, as `map_error` delivers it.
const SAME_PARAMETERS: &str = "create express account: Keys for idempotent requests can only be \
                               used with the same parameters they were first used with. Try using \
                               a key other than '{key}' if you meant to execute a different \
                               request.";

/// Stripe's refusal when the platform has not enabled Connect — the one that started this.
const NOT_SIGNED_UP: &str = "create express account: You can only create new accounts if you've \
                             signed up for Connect, which you can do at \
                             https://dashboard.stripe.com/account/applications/settings.";

/// The fragment a caller would match on to recognise the poisoning. Asserted as ABSENT in the
/// tests that matter, and as PRESENT in the control.
const SAME_PARAMETERS_MARKER: &str = "same parameters";

#[derive(Debug, Default)]
struct RailState {
    /// Idempotency key → the parameter fingerprint it was first used with, and the answer it is
    /// now bound to. Failures are stored exactly like successes: that is the whole point.
    bound: HashMap<String, (String, std::result::Result<OnboardingLink, RailError>)>,
    /// How many receiving positions were actually CREATED — the "Stripe call" being counted.
    created: usize,
    /// How many requests arrived at all, so a dedupe can be told from a caller that never asked.
    received: usize,
    /// While non-zero, the next creation is refused the way Stripe refused it.
    refusals: usize,
    /// Every key handed to the rail, in order.
    keys: Vec<String>,
}

/// A rail that enforces Stripe's idempotency contract for `onboard_payee`.
#[derive(Debug, Default)]
struct StripeLikeRail {
    state: Mutex<RailState>,
}

impl StripeLikeRail {
    fn lock(&self) -> std::sync::MutexGuard<'_, RailState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Refuse the next `count` creations the way Stripe refused the live one.
    fn refuse_next(&self, count: usize) {
        self.lock().refusals = count;
    }

    fn created(&self) -> usize {
        self.lock().created
    }

    fn received(&self) -> usize {
        self.lock().received
    }

    fn keys(&self) -> Vec<String> {
        self.lock().keys.clone()
    }

    /// What Stripe would consider the request's parameters — independently of how Ever Now builds its
    /// key, which is the thing under test and must not be used to judge itself.
    fn fingerprint(request: &OnboardPayee) -> String {
        format!(
            "type=express;country={};email={};entity={};business_url={}",
            request.country, request.contact, request.entity, request.profile_url
        )
    }
}

#[async_trait]
impl CheckoutRail for StripeLikeRail {
    async fn onboard_payee(
        &self,
        request: OnboardPayee,
    ) -> std::result::Result<OnboardingLink, RailError> {
        let key = request.idempotency_key.as_str().to_owned();
        let fingerprint = Self::fingerprint(&request);
        let mut state = self.lock();
        state.received += 1;
        state.keys.push(key.clone());

        if let Some((seen, answer)) = state.bound.get(&key) {
            if seen != &fingerprint {
                // The exact failure the defect produced.
                return Err(RailError::Permanent {
                    message: SAME_PARAMETERS.replace("{key}", &key),
                });
            }
            // A true replay: the first answer, and NOT a second account.
            return answer.clone();
        }

        let answer = if state.refusals > 0 {
            state.refusals -= 1;
            Err(RailError::Permanent {
                message: NOT_SIGNED_UP.to_owned(),
            })
        } else {
            state.created += 1;
            let id = format!("acct_{}", state.created);
            Ok(OnboardingLink {
                position: RailRef::new(Rail::new("stripe").expect("a static rail key"), id.clone()),
                url: format!("https://connect.stripe.test/setup/{id}"),
                expires_at: OffsetDateTime::now_utc() + time::Duration::minutes(5),
            })
        };
        // Bound whether it succeeded or failed — Stripe caches both, and a fake that only cached
        // successes would make the poisoning untestable.
        state.bound.insert(key, (fingerprint, answer.clone()));
        answer
    }

    async fn payee_standing(
        &self,
        _entity: &PlatformEntity,
        _position: &RailRef,
    ) -> std::result::Result<PayeeStanding, RailError> {
        unimplemented!("the payee-key tests never read standing")
    }

    async fn prepare_intent(
        &self,
        _request: PrepareIntent,
    ) -> std::result::Result<PreparedIntent, RailError> {
        unimplemented!("the payee-key tests never prepare a payment")
    }

    async fn prepare_hosted(
        &self,
        _request: PrepareHosted,
    ) -> std::result::Result<HostedSession, RailError> {
        unimplemented!("the payee-key tests never prepare a payment")
    }

    async fn inspect(
        &self,
        _entity: &PlatformEntity,
        _reference: &RailRef,
    ) -> std::result::Result<Inspected, RailError> {
        unimplemented!("the payee-key tests never inspect a payment")
    }

    async fn void(
        &self,
        _entity: &PlatformEntity,
        _reference: &RailRef,
    ) -> std::result::Result<VoidOutcome, RailError> {
        unimplemented!("the payee-key tests never void a payment")
    }

    fn verify_notification(
        &self,
        _entity: &PlatformEntity,
        _audience: NotificationAudience,
        _headers: &[(String, String)],
        _body: &[u8],
        _now: OffsetDateTime,
    ) -> std::result::Result<Notification, NotificationError> {
        unimplemented!("the payee-key tests never verify a notification")
    }
}

/// `FakeBackend` with our rail in front of it, and the payee row optionally forgotten.
///
/// # Why forgetting matters
///
/// The stored row is the FIRST guard against a second receiving position: once it exists,
/// `onboard` hands the rail an existing position and no account is created at all. That guard
/// would make every test here pass without the idempotency key doing anything.
///
/// `remember: false` reproduces the window the rail-side key exists for — the process died, or the
/// answer was lost, between "the rail created the account" and "the row was written". In that
/// window the key is the ONLY thing standing between a retry and a seller with two accounts.
struct TestBackend {
    inner: FakeBackend,
    rail: Arc<StripeLikeRail>,
    remember: bool,
}

impl TestBackend {
    fn new(rail: Arc<StripeLikeRail>, remember: bool) -> Self {
        Self {
            inner: FakeBackend::new(Arc::new(ever_now_plugin_payments_fake::FakeRail::new())),
            rail,
            remember,
        }
    }
}

#[async_trait]
impl CheckoutBackend for TestBackend {
    fn rail(&self) -> Arc<dyn CheckoutRail> {
        Arc::clone(&self.rail) as Arc<dyn CheckoutRail>
    }

    async fn payee(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        account_id: &str,
    ) -> Result<Option<PayeeRecord>> {
        self.inner.payee(conn, entity, account_id).await
    }

    async fn remember_payee(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        account_id: &str,
        position: &RailRef,
    ) -> Result<()> {
        if !self.remember {
            return Ok(());
        }
        self.inner
            .remember_payee(conn, entity, account_id, position)
            .await
    }

    async fn payer_position(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        payer: PayerIdentity<'_>,
    ) -> Result<Option<RailRef>> {
        self.inner.payer_position(conn, entity, payer).await
    }

    async fn remember_payer(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        payer: PayerIdentity<'_>,
        position: &RailRef,
        instrument: Option<PayerInstrument<'_>>,
        mandate_accepted_at: Option<OffsetDateTime>,
    ) -> Result<()> {
        self.inner
            .remember_payer(
                conn,
                entity,
                payer,
                position,
                instrument,
                mandate_accepted_at,
            )
            .await
    }

    async fn linked_parties(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        sellers: &[String],
        buyers: &[String],
    ) -> Result<std::collections::HashSet<(String, String)>> {
        self.inner
            .linked_parties(conn, entity, sellers, buyers)
            .await
    }

    fn linkage_ready(&self) -> bool {
        self.inner.linkage_ready()
    }

    async fn update_payee(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        standing: &PayeeStanding,
        now: OffsetDateTime,
    ) -> Result<()> {
        self.inner.update_payee(conn, entity, standing, now).await
    }

    async fn account_for_position(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        position: &RailRef,
    ) -> Result<Option<String>> {
        self.inner
            .account_for_position(conn, entity, position)
            .await
    }

    async fn payout_position(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        account_id: &str,
    ) -> Result<Option<RailRef>> {
        self.inner.payout_position(conn, entity, account_id).await
    }

    async fn register_seller_of_record(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        holder_account_id: &str,
        label: &str,
        registered_by: &str,
        now: OffsetDateTime,
    ) -> Result<Option<RailRef>> {
        self.inner
            .register_seller_of_record(conn, entity, holder_account_id, label, registered_by, now)
            .await
    }

    async fn sellers_of_record(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
    ) -> Result<Vec<RegisteredPayee>> {
        self.inner.sellers_of_record(conn, entity).await
    }

    async fn grant_payee(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        position: &RailRef,
        workspace_id: &str,
        kind: GrantKind,
        granted_by: &str,
        now: OffsetDateTime,
    ) -> Result<()> {
        self.inner
            .grant_payee(conn, entity, position, workspace_id, kind, granted_by, now)
            .await
    }

    async fn revoke_payee_grant(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        position: &RailRef,
        workspace_id: &str,
        revoked_by: &str,
        now: OffsetDateTime,
    ) -> Result<RevokeOutcome> {
        self.inner
            .revoke_payee_grant(conn, entity, position, workspace_id, revoked_by, now)
            .await
    }

    async fn workspace_payees(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        workspace_id: &str,
    ) -> Result<Vec<GrantedPayee>> {
        self.inner
            .workspace_payees(conn, entity, workspace_id)
            .await
    }

    async fn route_account(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        account_id: &str,
        workspace_id: &str,
        position: &RailRef,
        set_by: &str,
        now: OffsetDateTime,
    ) -> Result<RouteOutcome> {
        self.inner
            .route_account(
                conn,
                entity,
                account_id,
                workspace_id,
                position,
                set_by,
                now,
            )
            .await
    }

    async fn account_route(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        account_id: &str,
    ) -> Result<Option<RailRef>> {
        self.inner.account_route(conn, entity, account_id).await
    }

    async fn claim_delivery(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        audience: NotificationAudience,
        notification: &Notification,
        payload_digest: &str,
        now: OffsetDateTime,
    ) -> Result<DeliveryClaim> {
        self.inner
            .claim_delivery(conn, entity, audience, notification, payload_digest, now)
            .await
    }

    async fn finish_delivery(
        &self,
        conn: &mut PgConnection,
        event_id: &str,
        outcome: &str,
        now: OffsetDateTime,
    ) -> Result<()> {
        self.inner
            .finish_delivery(conn, event_id, outcome, now)
            .await
    }

    async fn release_delivery(
        &self,
        conn: &mut PgConnection,
        event_id: &str,
        note: &str,
    ) -> Result<()> {
        self.inner.release_delivery(conn, event_id, note).await
    }

    async fn record_hosted(
        &self,
        conn: &mut PgConnection,
        session: &RailRef,
        checkout_id: &str,
    ) -> Result<()> {
        self.inner.record_hosted(conn, session, checkout_id).await
    }

    async fn hosted_checkout(
        &self,
        conn: &mut PgConnection,
        session: &RailRef,
    ) -> Result<Option<String>> {
        self.inner.hosted_checkout(conn, session).await
    }

    async fn hosted_completed(
        &self,
        conn: &mut PgConnection,
        session: &RailRef,
        payment: &RailRef,
        now: OffsetDateTime,
    ) -> Result<()> {
        self.inner
            .hosted_completed(conn, session, payment, now)
            .await
    }
}

const ACCOUNT: &str = "01J0000000000000000000000A";

/// A pool for ONE test. `onboard` only needs a live connection — the payee state is in the fake
/// backend — so no schema is required.
async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — this is the money path"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    Some(connect(&url, 2).await.expect("unreachable database"))
}

fn deps(rail: Arc<StripeLikeRail>, remember: bool) -> CheckoutDeps {
    CheckoutDeps {
        backend: Arc::new(TestBackend::new(rail, remember)),
        scope: MoneyScope::launch_defaults(),
        web_url: "https://ever.test".to_owned(),
    }
}

/// The handle and the contact this seller starts with. Both reach Stripe's create-account call —
/// the handle as `business_profile.url`, the contact as `email` — so both are parameters a retry
/// can differ in, which is why [`start_as`] exists beside [`start`].
const HANDLE: &str = "maya";
const CONTACT: &str = "maya@example.test";

async fn start(
    pool: &PgPool,
    deps: &CheckoutDeps,
    country: &str,
) -> std::result::Result<(String, OffsetDateTime), OnboardRefusal> {
    start_as(pool, deps, HANDLE, CONTACT, country).await
}

/// One click, with every parameter a seller can change between two of them spelled out.
async fn start_as(
    pool: &PgPool,
    deps: &CheckoutDeps,
    handle: &str,
    contact: &str,
    country: &str,
) -> std::result::Result<(String, OffsetDateTime), OnboardRefusal> {
    onboard(
        pool,
        deps,
        ACCOUNT,
        handle,
        contact,
        country,
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("storage is fine; the rail's answer is the thing under test")
}

/// The control: the fake rail really does enforce Stripe's rule.
///
/// Every other test in this file asserts that the "same parameters" error does NOT appear. That is
/// an absence, and an absence is only evidence if the thing could have shown up. This drives the
/// rail directly with ONE key and two different parameter sets, and requires the error.
#[tokio::test]
async fn the_fake_rail_enforces_stripes_rule() {
    let rail = StripeLikeRail::default();
    let entity = MoneyScope::launch_defaults().platform_entity;
    let fixed = payee_idempotency_key(
        &Rail::new("stripe").expect("a static rail key"),
        &entity,
        ACCOUNT,
        "US",
        CONTACT,
        "https://ever.test/@maya",
        PAYEE_KIND,
    );
    let request = |country: &str| OnboardPayee {
        entity: entity.clone(),
        account: ACCOUNT.parse().expect("a ULID"),
        contact: CONTACT.to_owned(),
        profile_url: "https://ever.test/@maya".to_owned(),
        country: country.to_owned(),
        position: None,
        return_to: ever_now_payments_api::ReturnTo {
            success: "https://ever.test/ok".to_owned(),
            cancel: "https://ever.test/back".to_owned(),
        },
        idempotency_key: fixed.clone(),
    };

    rail.onboard_payee(request("US")).await.expect("the first");
    // The SAME key with different parameters — what the old key did on every country correction.
    let error = rail
        .onboard_payee(request("GB"))
        .await
        .expect_err("one key, two parameter sets");
    let RailError::Permanent { message } = error else {
        panic!("Stripe answers an idempotency mismatch permanently");
    };
    assert!(
        message.contains(SAME_PARAMETERS_MARKER),
        "the fake must be able to produce the very error the other tests assert away: {message}"
    );

    // And the counter-control: the same key with the SAME parameters is a replay, not an error,
    // and not a second account.
    assert_eq!(rail.created(), 1);
    rail.onboard_payee(request("US")).await.expect("a replay");
    assert_eq!(rail.created(), 1, "a replay creates nothing");
}

/// The same request twice is one account at the rail — with the stored row deliberately absent.
///
/// # The control
///
/// `received` is asserted to be 2. Without it, "one account was created" would also be satisfied
/// by a second call that never reached the rail at all, which proves nothing about the key.
#[tokio::test]
async fn the_same_request_twice_is_one_account() {
    let Some(pool) = pool().await else { return };
    let rail = Arc::new(StripeLikeRail::default());
    // `remember: false` — the row is missing, exactly as it would be if the process died between
    // the rail creating the account and the row being written. The key is the only guard left.
    let deps = deps(Arc::clone(&rail), false);

    let (first, _) = start(&pool, &deps, "US").await.expect("the first click");
    let (second, _) = start(&pool, &deps, "US").await.expect("the second click");

    assert_eq!(rail.received(), 2, "the rail was genuinely asked twice");
    assert_eq!(
        rail.created(),
        1,
        "and created ONE position: a seller with two is a seller whose money can land somewhere \
         they are not looking"
    );
    assert_eq!(first, second, "the replay returns the first answer");
    let keys = rail.keys();
    assert_eq!(keys[0], keys[1], "one request, one key");
}

/// A different country after a refusal gets a NEW key, and no "same parameters" error.
///
/// The failure above, end to end. The first attempt is refused the way Stripe refuses it and the
/// key is left holding that refusal; the seller then corrects their country.
///
/// # The control
///
/// [`the_fake_rail_enforces_stripes_rule`] proves this rail produces the "same parameters" error
/// when a key IS reused with different parameters — so its absence here is a fact about the key,
/// not about the fake being lenient. The two keys are also asserted to differ, which is the
/// mechanism, and the second attempt is asserted to SUCCEED, which is the outcome.
#[tokio::test]
async fn a_different_country_after_a_refusal_is_a_new_key() {
    let Some(pool) = pool().await else { return };
    let rail = Arc::new(StripeLikeRail::default());
    rail.refuse_next(1);
    let deps = deps(Arc::clone(&rail), true);

    // The refusal that started it: about the platform, not about this seller.
    let refusal = start(&pool, &deps, "US").await.expect_err("Connect is off");
    let OnboardRefusal::RailRefused(message) = &refusal else {
        panic!("a Connect refusal is the rail refusing: {refusal:?}");
    };
    assert!(message.contains("signed up for Connect"), "{message}");

    // The seller corrects their country. This is where the old key produced a day of
    // "keys for idempotent requests can only be used with the same parameters".
    let (url, _) = start(&pool, &deps, "GB")
        .await
        .expect("a corrected country is a NEW request, not a replay of the refused one");
    assert!(
        url.starts_with("https://connect.stripe.test/setup/"),
        "{url}"
    );

    let keys = rail.keys();
    assert_ne!(
        keys[0], keys[1],
        "a different country must derive a different key — this is the fix"
    );
    assert_eq!(
        rail.created(),
        1,
        "the corrected request created the account"
    );

    // The absence that matters, stated against the control above.
    let refused_again = start(&pool, &deps, "FR").await;
    if let Err(OnboardRefusal::RailRefused(message)) = &refused_again {
        assert!(
            !message.contains(SAME_PARAMETERS_MARKER),
            "no key may be poisoned by another request's refusal: {message}"
        );
    }
}

/// An identical retry after a refusal still replays the refusal — the documented residual.
///
/// Asserted rather than left implicit, because it is a deliberate choice and not an oversight: a
/// client cannot know whether a refused attempt created something, so minting a fresh key to get
/// past a refusal is how a seller ends up with two receiving positions. The seller's way out is a
/// corrected request, which the test above proves works immediately.
#[tokio::test]
async fn an_identical_retry_after_a_refusal_still_replays_it() {
    let Some(pool) = pool().await else { return };
    let rail = Arc::new(StripeLikeRail::default());
    rail.refuse_next(1);
    let deps = deps(Arc::clone(&rail), true);

    start(&pool, &deps, "US").await.expect_err("Connect is off");
    let again = start(&pool, &deps, "US")
        .await
        .expect_err("the same request");
    let OnboardRefusal::RailRefused(message) = &again else {
        panic!("the cached refusal is replayed: {again:?}");
    };
    assert!(
        message.contains("signed up for Connect"),
        "the ORIGINAL refusal is replayed, not an idempotency complaint: {message}"
    );
    assert!(
        !message.contains(SAME_PARAMETERS_MARKER),
        "an identical retry is not a parameter mismatch: {message}"
    );
    assert_eq!(rail.created(), 0, "and still no account was created");
}

/// A corrected EMAIL after a refusal gets a new key — the same defect, through the other
/// parameter a seller can change.
///
/// The country is the parameter the live report happened to turn on, but it is not the only one
/// that reaches Stripe's create-account call: `email` does, as does `business_profile.url`. A key
/// that covered only the country would leave a seller who fixes a typo in their address holding
/// the identical poisoned key — the same day of "keys for idempotent requests can only be used
/// with the same parameters", reached by a different click.
///
/// # The control
///
/// [`the_fake_rail_enforces_stripes_rule`] proves this rail emits that error when a key IS reused
/// across parameter sets, so its absence here is a fact about the key. The keys are also asserted
/// to differ, which is the mechanism, and the corrected attempt to SUCCEED, which is the outcome.
#[tokio::test]
async fn a_corrected_email_after_a_refusal_is_a_new_key() {
    let Some(pool) = pool().await else { return };
    let rail = Arc::new(StripeLikeRail::default());
    rail.refuse_next(1);
    let deps = deps(Arc::clone(&rail), true);

    start_as(&pool, &deps, HANDLE, "maya@exmaple.test", "US")
        .await
        .expect_err("Connect is off");

    // The seller notices the typo in their own address and fixes it.
    let (url, _) = start_as(&pool, &deps, HANDLE, CONTACT, "US")
        .await
        .expect("a corrected email is a NEW request, not a replay of the refused one");
    assert!(
        url.starts_with("https://connect.stripe.test/setup/"),
        "{url}"
    );

    let keys = rail.keys();
    assert_ne!(
        keys[0], keys[1],
        "a different email must derive a different key: it is a different request at the rail"
    );
    assert_eq!(
        rail.created(),
        1,
        "the corrected request created the account"
    );
}

/// A changed HANDLE after a refusal gets a new key.
///
/// The handle is not sent to the rail as a handle — it becomes `business_profile.url`, through
/// `{web_url}/@{handle}` (`ever_now_core::profile_url`). So a seller who renames themselves between
/// two clicks is making a different create-account request whether or not anything on this side
/// calls it one, and the key has to agree with the rail about that.
///
/// # The control
///
/// As above: the fake's ability to produce the error is proven separately, and the differing keys
/// are asserted directly rather than inferred from the absence of a failure.
#[tokio::test]
async fn a_changed_handle_after_a_refusal_is_a_new_key() {
    let Some(pool) = pool().await else { return };
    let rail = Arc::new(StripeLikeRail::default());
    rail.refuse_next(1);
    let deps = deps(Arc::clone(&rail), true);

    start_as(&pool, &deps, "maya-draft", CONTACT, "US")
        .await
        .expect_err("Connect is off");

    let (url, _) = start_as(&pool, &deps, HANDLE, CONTACT, "US")
        .await
        .expect("a renamed seller is a NEW request, not a replay of the refused one");
    assert!(
        url.starts_with("https://connect.stripe.test/setup/"),
        "{url}"
    );

    let keys = rail.keys();
    assert_ne!(
        keys[0], keys[1],
        "a different business profile URL must derive a different key"
    );
    assert_eq!(rail.created(), 1, "the renamed request created the account");
}

/// Everything a seller can change unchanged is still ONE account — with the row deliberately
/// absent, so only the key is guarding.
///
/// This is the replay-safety property the wider key must not cost. Widening a key trades away
/// dedupe if it is widened onto something that moves on its own; handle, contact and country are
/// all things a person types and then leaves alone, so two clicks in a row still dedupe.
///
/// # The control
///
/// `received` is asserted to be 2, so "one account" is about the key rather than about a second
/// call that never reached the rail.
#[tokio::test]
async fn an_unchanged_click_still_dedupes_across_every_parameter() {
    let Some(pool) = pool().await else { return };
    let rail = Arc::new(StripeLikeRail::default());
    let deps = deps(Arc::clone(&rail), false);

    let (first, _) = start_as(&pool, &deps, HANDLE, CONTACT, "US")
        .await
        .expect("the first click");
    let (second, _) = start_as(&pool, &deps, HANDLE, CONTACT, "us")
        .await
        .expect("the second click, with the country typed in lower case");

    assert_eq!(rail.received(), 2, "the rail was genuinely asked twice");
    assert_eq!(rail.created(), 1, "and created ONE position");
    assert_eq!(first, second, "the replay returns the first answer");
    let keys = rail.keys();
    assert_eq!(keys[0], keys[1], "one request, one key");
}
