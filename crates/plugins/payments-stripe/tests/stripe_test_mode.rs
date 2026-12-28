// SPDX-License-Identifier: Apache-2.0
//! The Stripe rail against **real Stripe, in test mode**.
//!
//! Unit tests prove the mapping compiles and classifies; only Stripe itself can prove the
//! requests are ones Stripe accepts. This test drives authorize → capture → refund, and a
//! second authorize → release, on real test-mode `PaymentIntent`s with the shared `pm_card_visa`
//! payment method.
//!
//! Gated on `STRIPE_SECRET_TEST_KEY`. Without it the suite skips — and a skip is only honest
//! while somebody can MAKE it a failure, so `EVER_NOW_REQUIRE_STRIPE=1` turns the absence into a
//! refusal to pass. CI sets it in the job that holds the keys; a developer without them still
//! gets a skip. A live-mode key is refused outright.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]
#![allow(
    clippy::too_many_lines,
    reason = "each live test is one CONVERSATION with Stripe — place, adopt, capture, re-adopt, \
              refund — and splitting it into helpers would hide which call the state came from, \
              which is the only thing these tests exist to pin down"
)]

use std::collections::BTreeMap;

use ever_now_core::{Currency, Money, PlatformEntity};
use ever_now_payments_api::{
    AuthorizeRequest, CaptureMode, CaptureRequest, CheckoutRail, IdempotencyKey, InspectedStatus,
    OnboardPayee, PayerRef, PaymentRail, PrepareIntent, RailMode, RefundRequest, RefundStatus,
    ReleaseRequest, ReturnTo, VoidOutcome,
};
use ever_now_plugin_payments_stripe::{StripeConfig, StripeRail};

const ENV_KEY: &str = "STRIPE_SECRET_TEST_KEY";
/// The publishable key the browser is initialised with, under the name the credentials file uses.
///
/// Named explicitly rather than defaulted. `StripeConfig`'s default is `STRIPE_PUBLISHABLE_KEY`,
/// and the file these keys live in holds `STRIPE_PUBLISHABLE_TEST_KEY` — so sourcing that file
/// exactly as the README says and running this suite produced a RED checkout test on an assertion
/// about `pk_test_`, for no reason but a name. A test whose documented invocation fails is worse
/// than one that skips: it teaches a reader that red is normal here.
const PUBLISHABLE_ENV: &str = "STRIPE_PUBLISHABLE_TEST_KEY";

/// The variable this suite puts its linkage pepper in. Its own name, so a developer's real
/// `EVER_NOW_LINKAGE_PEPPER` is neither read nor overwritten by running the tests.
const PEPPER_ENV: &str = "EVER_NOW_LINKAGE_PEPPER_TEST";

/// The variable a caller sets to say "this run MUST exercise real Stripe".
///
/// # Why a skip needed a way to become a failure
///
/// `rail()` returns `None` without a key and prints why — and libtest **swallows a passing test's
/// stderr**, so five vacuous passes are byte-identical to five real ones:
///
/// ```text
/// running 5 tests
/// test express_onboarding_against_stripe_test_mode ... ok
/// test result: ok. 5 passed
/// ```
///
/// `tools/preflight.sh` runs `cargo test --workspace --quiet`, so the gate that exists to catch
/// exactly this kind of absence could not see it. The skip stays the default (test-mode
/// credentials are deliberately not on every machine) and CI sets this variable in the job that
/// HAS the keys, which turns the same file from "may skip" into "must run".
const REQUIRE: &str = "EVER_NOW_REQUIRE_STRIPE";

fn rail() -> Option<StripeRail> {
    let Ok(secret) = std::env::var(ENV_KEY) else {
        assert!(
            std::env::var(REQUIRE).is_err(),
            "{REQUIRE} is set, so this run claims to exercise real Stripe — and {ENV_KEY} is not \
             set, so it cannot. Refusing to pass vacuously."
        );
        eprintln!(
            "SKIPPED: {ENV_KEY} is not set — this test exercises the rail against real Stripe \
             test mode and cannot run without a test-mode secret key. Set {REQUIRE}=1 to make \
             this absence a failure instead."
        );
        return None;
    };
    // Never against live money. The check names the shape, never the value.
    assert!(
        secret.starts_with("sk_test_") || secret.starts_with("rk_test_"),
        "{ENV_KEY} does not look like a TEST-mode key; refusing to run the integration test"
    );
    drop(secret);
    assert!(
        std::env::var(PUBLISHABLE_ENV).is_ok(),
        "{ENV_KEY} is set but {PUBLISHABLE_ENV} is not — the checkout surface serves the browser \
         a publishable key, and a preparation without one is a sheet that cannot initialise"
    );

    // The shared test payment method `pm_card_visa` is chargeable without a customer in test
    // mode; it is mapped to the nil account this test pays as.
    let mut payers = serde_json::Map::new();
    payers.insert(
        ulid::Ulid::nil().to_string(),
        serde_json::json!({ "payment_method": "pm_card_visa" }),
    );
    let config = StripeConfig::parse(&serde_json::json!({
        "entities": {
            "ever-technologies-ltd": {
                "secret_key_env": ENV_KEY,
                "publishable_key_env": PUBLISHABLE_ENV,
                "linkage_pepper_env": PEPPER_ENV,
                "payers": payers
            }
        }
    }))
    .expect("config is valid");
    // `from_parts`, not `from_env`, for one reason: the linkage pepper.
    //
    // It is not a credential a developer has — it is a key a deployment chooses — so there is no
    // variable to set and no file to source, and a suite that just ran without one would read back
    // `None` for the card identity and call that a pass. Supplying it through the resolver keeps it
    // inside this process, where a fixed value is harmless: the digest is only ever compared to
    // itself within one run and is written to no database here.
    //
    // Every other name falls through to the real environment, so the credentials this suite is
    // actually gated on still come from where the README says they do.
    Some(
        StripeRail::from_parts(&config, |name| {
            if name == PEPPER_ENV {
                Some("test-mode-pepper-not-a-secret".to_owned())
            } else {
                std::env::var(name).ok()
            }
        })
        .expect("the env var is set — checked above"),
    )
}

fn entity() -> PlatformEntity {
    PlatformEntity::new("ever-technologies-ltd").expect("valid entity key")
}

fn payer() -> PayerRef {
    PayerRef {
        account: ulid::Ulid::nil(),
        instrument: None,
    }
}

/// Unique keys per run: a key replayed from a previous run would idempotently return that run's
/// `PaymentIntent` — already captured — and every step after would fail on stale state. The nanos
/// suffix says what the test means: "a new action", not "the same action again".
/// A per-run suffix, so two runs of one test do not collide at the rail.
fn nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default()
}

fn key(rail: &StripeRail, name: &str) -> IdempotencyKey {
    // A clock alone is not unique. Tests in one binary run CONCURRENTLY, so two calls can read
    // the same nanosecond — and then two ids a test believes are distinct are one id, the second
    // insert fails on a key it believed was fresh, and the failure reads as a product defect.
    //
    // 🔴 The counter is a SEPARATE FIELD, not added to the clock. Adding it looked right and is
    // not: a sum is one number two different pairs can reach — a call at tick T with counter 5
    // and a call at tick T+2 with counter 3 render the same string. A concurrency test meets it
    // only by chance (2 in 2000), so it can pass a test written to prove it cannot happen.
    //
    // Rendered side by side the pair is injective, because the counter alone already is: every
    // caller gets its own value from one atomic. The clock is what keeps ids fresh across RUNS;
    // the counter is what keeps them distinct within one.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    IdempotencyKey::scoped(rail.rail(), &format!("it-{name}-{nanos}-{seq}"))
}

#[tokio::test]
async fn authorize_capture_refund_and_release_against_stripe_test_mode() {
    let Some(rail) = rail() else { return };
    let amount = Money::from_minor(1_234, Currency::Usd);

    // authorize → a manual-capture PaymentIntent, confirmed, waiting for capture.
    let hold = rail
        .authorize(AuthorizeRequest {
            entity: entity(),
            payer: payer(),
            amount,
            hold_until: None,
            idempotency_key: key(&rail, "auth"),
            existing_hold: None,
        })
        .await
        .expect("authorize against test mode");
    assert_eq!(hold.reference.rail.as_str(), "stripe");
    assert!(
        hold.reference.id.starts_with("pi_"),
        "a stripe hold is a PaymentIntent, got `{}`",
        hold.reference.id
    );

    // capture → the money is taken; the reference is the CHARGE, the object refunds and
    // source_transaction transfers run against.
    let capture = rail
        .capture(CaptureRequest {
            entity: entity(),
            hold: Some(hold.reference.clone()),
            payer: payer(),
            amount,
            idempotency_key: key(&rail, "cap"),
            existing: None,
        })
        .await
        .expect("capture against test mode");
    assert!(
        capture.reference.id.starts_with("ch_"),
        "a stripe capture reference is a charge, got `{}`",
        capture.reference.id
    );

    // refund (partial — the pro-rata case) → committed; test-mode card refunds usually settle
    // immediately, but Pending is an equally honest answer.
    let refund = rail
        .refund(RefundRequest {
            entity: entity(),
            capture: capture.reference.clone(),
            amount: Money::from_minor(500, Currency::Usd),
            idempotency_key: key(&rail, "ref"),
        })
        .await
        .expect("refund against test mode");
    assert!(
        refund.reference.id.starts_with("re_"),
        "got `{}`",
        refund.reference.id
    );
    assert!(
        matches!(refund.status, RefundStatus::Settled | RefundStatus::Pending),
        "a fresh test-mode refund settles or pends, got {:?}",
        refund.status
    );

    // authorize → release: the outbid-leader path, and its idempotency — releasing twice is
    // success both times.
    let second = rail
        .authorize(AuthorizeRequest {
            entity: entity(),
            payer: payer(),
            amount,
            hold_until: None,
            idempotency_key: key(&rail, "auth2"),
            existing_hold: None,
        })
        .await
        .expect("second authorize");
    let release = ReleaseRequest {
        entity: entity(),
        hold: second.reference,
        amount,
        idempotency_key: key(&rail, "rel"),
    };
    rail.release(release.clone()).await.expect("release");
    rail.release(release)
        .await
        .expect("releasing an already-released hold is success, confirmed against the rail");
}

/// The buyer-facing surface against real Stripe: a payment is prepared, is readable, and is
/// cancellable — twice, because a void that raced another void must be success and not an error.
///
/// The browser credential is asserted only by SHAPE. Printing it would put a live client secret in
/// a CI log, and the type redacts itself in `Debug` for the same reason.
#[tokio::test]
async fn the_checkout_surface_prepares_inspects_and_voids_against_stripe_test_mode() {
    let Some(rail) = rail() else { return };
    let amount = Money::from_minor(6_825, Currency::Usd);
    let checkout_id = format!("it-checkout-{}", nanos());

    let prepared = rail
        .prepare_intent(PrepareIntent {
            entity: entity(),
            amount,
            capture: CaptureMode::Deferred,
            payer: None,
            payer_contact: format!("{checkout_id}@buyer.invalid"),
            payer_is_account: false,
            save_instrument: true,
            descriptor_suffix: None,
            metadata: BTreeMap::from([("checkout_id".to_owned(), checkout_id.clone())]),
            idempotency_key: key(&rail, "prepare"),
        })
        .await
        .expect("prepare a payment against test mode");

    assert!(
        prepared.reference.id.starts_with("pi_"),
        "a prepared stripe payment is a PaymentIntent, got `{}`",
        prepared.reference.id
    );
    assert_eq!(prepared.mode, RailMode::Test, "TEST keys must report test");
    assert!(
        prepared.browser_key.starts_with("pk_test_"),
        "the browser key must be the publishable TEST key"
    );
    assert!(
        prepared
            .browser_credential
            .expose()
            .starts_with(&prepared.reference.id),
        "a client secret belongs to its own payment"
    );
    assert_eq!(
        format!("{:?}", prepared.browser_credential),
        "Secret(<redacted>)",
        "the credential must not be printable — a CI log is not a place for one"
    );
    // The rail created a payer object and handed it back for the caller to persist (D93's
    // mandate needs the instrument attached to a customer we can find again).
    assert!(
        prepared
            .payer
            .as_ref()
            .is_some_and(|payer| payer.id.starts_with("cus_")),
        "a prepared payment must name the customer it runs under"
    );

    // Readable, and awaiting the payer: nobody has typed a card.
    let inspected = rail
        .inspect(&entity(), &prepared.reference)
        .await
        .expect("inspect against test mode");
    assert_eq!(inspected.status, InspectedStatus::AwaitingPayer);
    assert_eq!(
        inspected.instrument_identity, None,
        "no card has been typed, so the rail cannot name one. This is the control for the paid \
         case in `the_adopt_paths_against_stripe_test_mode`: without it, `Some(...)` there would \
         also be what a field hard-coded to a value would produce"
    );
    assert_eq!(
        inspected.amount, amount,
        "the amount is the charge, fee included"
    );
    assert_eq!(
        inspected.metadata.get("checkout_id").map(String::as_str),
        Some(checkout_id.as_str()),
        "the checkout id must survive the round trip — it is how a notification finds its row"
    );

    // Cancellable, and cancelling twice is success. The sweep and the hosted fallback both void
    // payments they may have voided already, and an error there would park a job over nothing.
    assert_eq!(
        rail.void(&entity(), &prepared.reference)
            .await
            .expect("void against test mode"),
        VoidOutcome::Voided
    );
    assert_eq!(
        rail.void(&entity(), &prepared.reference)
            .await
            .expect("voiding an already-cancelled payment is success"),
        VoidOutcome::Voided
    );
    assert_eq!(
        rail.inspect(&entity(), &prepared.reference)
            .await
            .expect("inspect")
            .status,
        InspectedStatus::Cancelled
    );
}

/// The adopt paths against real Stripe — the heart of the checkout design.
///
/// `authorize(existing_hold)` must retrieve the payment the checkout already placed and answer
/// with it, never mint a second one; `capture(existing)` must capture it if held and ADOPT it if
/// the rail already took the money. Only Stripe can prove these are requests Stripe accepts.
#[tokio::test]
async fn the_adopt_paths_against_stripe_test_mode() {
    let Some(rail) = rail() else { return };
    let amount = Money::from_minor(2_468, Currency::Usd);

    // A payment in `requires_capture`, standing in for one a checkout placed in a browser.
    let placed = rail
        .authorize(AuthorizeRequest {
            entity: entity(),
            payer: payer(),
            amount,
            hold_until: None,
            idempotency_key: key(&rail, "adopt-place"),
            existing_hold: None,
        })
        .await
        .expect("place a hold to adopt");
    let captured_intent = placed.reference.clone();

    // ADOPT. A different idempotency key, so a rail-level replay cannot be what makes this pass:
    // the answer must come from retrieving the named payment.
    let adopted = rail
        .authorize(AuthorizeRequest {
            entity: entity(),
            payer: payer(),
            amount,
            hold_until: None,
            idempotency_key: key(&rail, "adopt-take"),
            existing_hold: Some(placed.reference.clone()),
        })
        .await
        .expect("adopt an existing hold against test mode");
    assert_eq!(
        adopted.reference, placed.reference,
        "adopting must answer with the SAME payment; a new pi_ here is a second authorisation"
    );
    assert_eq!(adopted.amount, amount);
    assert!(
        adopted.expires_at.is_some(),
        "adopting reads `capture_before` off the charge — the first time that field is real"
    );
    assert!(
        adopted
            .instrument
            .as_ref()
            .is_some_and(|pm| pm.id.starts_with("pm_")),
        "the adopt must report the instrument the rail actually charged"
    );

    // capture-or-adopt: the payment is still held, so this captures it.
    let captured = rail
        .capture(CaptureRequest {
            entity: entity(),
            hold: Some(placed.reference.clone()),
            payer: payer(),
            amount,
            idempotency_key: key(&rail, "adopt-cap"),
            existing: Some(placed.reference.clone()),
        })
        .await
        .expect("capture a prepared payment against test mode");
    assert!(
        captured.reference.id.starts_with("ch_"),
        "a capture reference is the charge, got `{}`",
        captured.reference.id
    );

    // ...and again: the rail has already taken the money, so this ADOPTS rather than charging a
    // second time. This is the path a redelivered notification and a retried job both take.
    let readopted = rail
        .capture(CaptureRequest {
            entity: entity(),
            hold: Some(placed.reference.clone()),
            payer: payer(),
            amount,
            idempotency_key: key(&rail, "adopt-cap2"),
            existing: Some(placed.reference),
        })
        .await
        .expect("adopting an already-captured payment against test mode");
    assert_eq!(
        readopted.reference, captured.reference,
        "adopting a captured payment must answer with the SAME charge — a second charge here \
         would be the buyer paying twice"
    );

    // The card behind the payment, off the same charge — FR-040's first input, from real Stripe.
    //
    // Only Stripe can prove this field is populated on a real charge. The extraction walks
    // `latest_charge.payment_method_details.card.fingerprint`, and every part of that path is a
    // shape this repository asserts about somebody else's API: an unexpanded charge, a renamed
    // field or a method that reports its card elsewhere all produce `None` — silently, and
    // indistinguishably from "this card is not linked to anything".
    let inspected = rail
        .inspect(&entity(), &captured_intent)
        .await
        .expect("inspect the captured payment against test mode");
    let identity = inspected
        .instrument_identity
        .expect("a captured card payment must name the card it was paid with");
    assert_eq!(
        identity.len(),
        64,
        "the identity must be the rail's own HMAC-SHA256 digest in hex, not Stripe's fingerprint \n         (which is ~16 chars and is the reusable provider identifier FR-043 forbids keeping): got \n         `{identity}`"
    );
    assert!(
        !identity.is_empty(),
        "an empty identity is worse than none: it would group every blank together as one party"
    );
    assert_eq!(
        rail.inspect(&entity(), &captured_intent)
            .await
            .expect("inspect again")
            .instrument_identity
            .as_deref(),
        Some(identity.as_str()),
        "the identity must be STABLE across reads — a value that changed per request would link \
         nothing to anything, which is the failure that passes every test that only asks for Some"
    );

    // The refund runs against the charge, which is what makes the adopt's answer load-bearing.
    let refund = rail
        .refund(RefundRequest {
            entity: entity(),
            capture: captured.reference,
            amount,
            idempotency_key: key(&rail, "adopt-ref"),
        })
        .await
        .expect("refund the adopted capture");
    assert!(matches!(
        refund.status,
        RefundStatus::Settled | RefundStatus::Pending
    ));
}

/// The read-only readiness (`payee_readiness`) against real Stripe: GETs only, nothing created.
///
/// With a key this suite can run on at all, Stripe accepts the key, so the answer is one of
/// three, and each has to be the right sentence: `yes` (the platform has a connected account),
/// `no` because the account has not signed up for Connect (Stripe's own `platform_account_required`
/// to a read of an account that is nobody's — the same refusal the first onboarding would get),
/// or "not proven". Which one is printed, because it is the thing an operator wants to know
/// about the account behind this key. A `no` for any OTHER reason is a failure of this code: the
/// key works, as every other test here shows.
#[tokio::test]
async fn payee_readiness_against_stripe_test_mode() {
    let Some(rail) = rail() else { return };
    let readiness = rail.payee_readiness(&entity()).await;
    eprintln!(
        "payee readiness against Stripe test mode: can_onboard={:?} — {}",
        readiness.can_onboard, readiness.detail
    );
    assert_eq!(readiness.mode, Some(RailMode::Test));
    assert!(
        readiness.detail.starts_with("Stripe accepted the key"),
        "Stripe refused a read with the key every other test here runs on: {}",
        readiness.detail
    );
    match readiness.can_onboard {
        Some(true) => assert!(readiness.detail.contains("already has a connected account")),
        Some(false) => {
            assert!(
                readiness.detail.contains("has not signed up for Connect"),
                "{}",
                readiness.detail
            );
            // Stripe's own sentence rides along, whole.
            assert!(
                readiness.detail.contains("Only Stripe Connect platforms"),
                "{}",
                readiness.detail
            );
        }
        None => assert!(readiness.detail.contains("no connected account yet")),
    }
    // And an entity this rail has no credentials for is a plain no, with no call made.
    let stranger = PlatformEntity::new("no-such-entity").expect("valid entity key");
    let none = rail.payee_readiness(&stranger).await;
    assert_eq!(none.can_onboard, Some(false));
    assert_eq!(none.mode, None);
}

/// Connect Express onboarding against real Stripe (D77): an account the SELLER owns, and a link
/// they follow. D2 — no bank detail ever reaches Ever Now, which is why this is a redirect.
///
/// One seller per region the payout list spans, because what Stripe accepts depends on the
/// account's country: the request that asked for `transfers` alone was refused for the US with
/// "You cannot request the `transfers` capability without the `card_payments` capability for
/// accounts in US". The US, the UK, Canada and Switzerland are cross-border payees for the
/// Bulgarian launch entity (D66); Bulgaria is its own country and stands for the EEA.
#[tokio::test]
async fn express_onboarding_against_stripe_test_mode() {
    let Some(rail) = rail() else { return };
    let stripe = stripe::Client::new(std::env::var(ENV_KEY).expect("rail() checked it"));

    for country in ["US", "GB", "CA", "CH", "BG"] {
        let onboarded = rail
            .onboard_payee(OnboardPayee {
                entity: entity(),
                account: ulid::Ulid::new(),
                contact: format!("payee-{}@seller.invalid", nanos()),
                profile_url: "https://now.ever.co/it-payee".to_owned(),
                country: country.to_owned(),
                position: None,
                return_to: ReturnTo {
                    success: "https://now.ever.co/dashboard/payouts?return=1".to_owned(),
                    cancel: "https://now.ever.co/dashboard/payouts?refresh=1".to_owned(),
                },
                idempotency_key: key(&rail, &format!("onboard-{country}")),
            })
            .await;

        // Creating a connected account needs the platform to have signed up for Connect, which is
        // a dashboard action on the Stripe account and not something this code can do or work
        // around. It is a DIFFERENT thing from the transfers capability being enabled.
        //
        // Skipping loudly and only on this exact refusal keeps the gate honest both ways: the day
        // Connect is signed up the test starts running with no edit, and any OTHER failure — a
        // malformed request, a rejected parameter, a capability Stripe will not grant in one
        // country, a changed response shape — still fails here rather than being absorbed by a
        // blanket "onboarding is expected to be broken".
        let link = match onboarded {
            Ok(link) => link,
            Err(error) if error.to_string().contains("signed up for Connect") => {
                eprintln!(
                    "SKIPPED: express_onboarding_against_stripe_test_mode — this Stripe account \
                     has not signed up for Connect, so no connected account can be created in \
                     test mode either. Enable it at https://dashboard.stripe.com/connect (account \
                     setting), then this test runs with no code change."
                );
                return;
            }
            Err(error) => {
                panic!("create an Express account in {country} against test mode: {error}")
            }
        };

        assert!(
            link.position.id.starts_with("acct_"),
            "{country}: an Express position is a connected account, got `{}`",
            link.position.id
        );
        assert!(
            link.url.starts_with("https://connect.stripe.com/"),
            "{country}: the payee must be sent to the RAIL's own onboarding page, got `{}`",
            link.url
        );

        // Read it back. A brand-new Express account cannot receive money yet, and saying so is
        // the whole point: a seller told "enabled" before Stripe agrees is a seller expecting a
        // payout that will not arrive.
        let standing = rail
            .payee_standing(&entity(), &link.position)
            .await
            .expect("read the payee's standing against test mode");
        assert_eq!(standing.position, link.position);
        assert!(
            !standing.can_receive,
            "{country}: a payee who has submitted nothing must not be reported as payable"
        );
        assert!(!standing.onboarding_complete);
        assert!(
            !standing.outstanding.is_empty(),
            "{country}: Stripe must be telling us what it still wants from this payee"
        );

        // And Stripe recorded both capabilities: the account exists with `transfers`, which every
        // payout needs, and `card_payments`, without which `transfers` is refused in some
        // countries. A capability Stripe dropped would be missing here, not merely inactive.
        let account = stripe_connect::account::RetrieveAccount::new(link.position.id.as_str())
            .send(&stripe)
            .await
            .expect("read the Express account back from test mode");
        let capabilities = account
            .capabilities
            .unwrap_or_else(|| panic!("{country}: Stripe returned no capabilities"));
        assert!(
            capabilities.transfers.is_some(),
            "{country}: the account must carry the transfers capability"
        );
        assert!(
            capabilities.card_payments.is_some(),
            "{country}: the account must carry the card_payments capability"
        );
    }
}

/// A country outside the entity's payout regions is refused BEFORE an account is created (D72
/// §2.3) — never promise a payout the rail cannot make.
///
/// This one needs no network, which is the point: the refusal happens in our own configuration
/// check, so a seller in an unsupported country never reaches Stripe at all.
#[tokio::test]
async fn a_payee_outside_the_payout_regions_is_refused_before_any_account_exists() {
    let Some(rail) = rail() else { return };
    let error = rail
        .onboard_payee(OnboardPayee {
            entity: entity(),
            account: ulid::Ulid::new(),
            contact: format!("payee-{}@seller.invalid", nanos()),
            profile_url: "https://now.ever.co/it-payee".to_owned(),
            // Not in `default_payout_countries`.
            country: "AQ".to_owned(),
            position: None,
            return_to: ReturnTo {
                success: "https://now.ever.co/dashboard/payouts?return=1".to_owned(),
                cancel: "https://now.ever.co/dashboard/payouts?refresh=1".to_owned(),
            },
            idempotency_key: key(&rail, "onboard-bad"),
        })
        .await
        .expect_err("a country outside the payout regions must be refused");
    assert!(
        error.to_string().contains("AQ"),
        "the refusal must name the country, got: {error}"
    );
}
