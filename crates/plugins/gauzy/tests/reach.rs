// SPDX-License-Identifier: Apache-2.0
//! What the Gauzy client will and will not do with a reply, against the fake Gauzy (its
//! redirect and reflected-body vectors, and its size limit). No database: these are properties
//! of the transport every connector call goes through.
//!
//! The vectors that are about the URL itself — the backslash, the private ranges, the fragment, a
//! name resolving to loopback — are `ever_now_gauzy_client::reach`'s unit tests and, through a
//! connect, `connector.rs`'s `a_seller_url_that_reaches_inside_is_refused_before_any_request`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "assertions in tests are the point"
)]

use ever_now_gauzy_client::fake::{FakeConfig, FakeGauzy, Injected};
use ever_now_gauzy_client::{Client, GauzyError, MAX_BODY, Reach, Secret, Transport};

const EMPLOYEE: &str = "00000000-0000-4000-8000-0000000000e1";

async fn fake() -> FakeGauzy {
    FakeGauzy::start(FakeConfig::with_employees(&[EMPLOYEE]))
        .await
        .expect("a fake Gauzy on loopback")
}

fn client(fake: &FakeGauzy) -> Client {
    let transport = Transport::new(Reach::WITH_LOOPBACK).expect("a transport");
    Client::new(fake.url(), &transport).expect("a client")
}

fn token(fake: &FakeGauzy) -> Secret {
    Secret::new(fake.refresh_token().expect("a token"))
}

/// A redirect is never followed: a Gauzy that passed the connect test cannot send the
/// worker to an internal URL. The control: an ordinary client, which follows redirects, does reach
/// the target — so the empty request log above is the client refusing, not the target being
/// unreachable.
#[tokio::test]
async fn a_redirect_is_never_followed() {
    let gauzy = fake().await;
    let inside = fake().await;
    let target = format!("{}/api/auth/refresh-token", inside.url());
    gauzy.inject(Injected::Redirect(target.clone()));
    let refused = client(&gauzy)
        .refresh(&token(&gauzy))
        .await
        .expect_err("a redirect is a refusal");
    assert!(
        matches!(refused, GauzyError::Rejected { status: 307, .. }),
        "{refused:?}"
    );
    assert!(
        inside.requests().is_empty(),
        "the target was reached: {:?}",
        inside.requests()
    );

    // The control.
    gauzy.inject(Injected::Redirect(target));
    let ordinary = reqwest::Client::new()
        .post(format!("{}/api/auth/refresh-token", gauzy.url()))
        .json(&serde_json::json!({ "refresh_token": "x" }))
        .send()
        .await
        .expect("an ordinary client follows");
    assert!(ordinary.status().is_client_error(), "the target answered");
    assert_eq!(
        inside.requests().len(),
        1,
        "an ordinary client reaches the redirect's target"
    );
}

/// An error reply that is not Gauzy's own Nest-shaped message is never echoed: whatever a
/// misdirected request reached stays out of the seller's console. The control: Gauzy's own message
/// is echoed.
#[tokio::test]
async fn only_gauzys_own_message_is_echoed_never_a_raw_body() {
    let gauzy = fake().await;
    let client = client(&gauzy);
    for status in [500, 400] {
        gauzy.inject(Injected::Raw(
            status,
            "<html>internal admin console: secret=42</html>".to_owned(),
        ));
        let error = client.refresh(&token(&gauzy)).await.expect_err("a failure");
        let text = error.to_string();
        assert!(
            !text.contains("secret=42") && !text.contains("<html>"),
            "{text}"
        );
        assert!(text.contains("no message"), "{text}");
    }
    // The control.
    gauzy.fail_refresh(400, 1);
    let error = client.refresh(&token(&gauzy)).await.expect_err("a refusal");
    assert!(
        error.to_string().contains("injected refresh failure"),
        "{error}"
    );
}

/// A reply larger than the limit is refused, whether it says its length or not; the control
/// is the same call answered normally.
#[tokio::test]
async fn a_reply_larger_than_the_limit_is_refused_unread() {
    let gauzy = fake().await;
    let client = client(&gauzy);
    let pair = client.refresh(&token(&gauzy)).await.expect("refresh");
    let organization = gauzy.organization_id();
    let tenant = gauzy.tenant_id();
    for chunked in [false, true] {
        gauzy.inject(Injected::Oversized {
            bytes: MAX_BODY * 2,
            chunked,
        });
        let error = client
            .employees(&pair.access, &tenant, &organization)
            .await
            .expect_err("too large");
        assert!(
            matches!(&error, GauzyError::Unreadable(text) if text.contains("larger than")),
            "chunked = {chunked}: {error:?}"
        );
    }
    // The control.
    let employees = client
        .employees(&pair.access, &tenant, &organization)
        .await
        .expect("a normal reply reads");
    assert_eq!(employees.len(), 1);
}

/// A name that resolves to loopback is refused by the resolver on a production reach, before a
/// connection is made; the control is the development reach, which lets it connect (the TLS
/// handshake then fails against the plain-http fake, which is not a refusal of the address).
#[tokio::test]
async fn a_name_resolving_to_loopback_is_refused_at_connection_time() {
    let gauzy = fake().await;
    let url = format!("https://localhost:{}", gauzy.port());
    let production = Transport::new(Reach::PUBLIC).expect("a transport");
    let refused = Client::new(&url, &production)
        .expect("the URL itself is fine")
        .refresh(&token(&gauzy))
        .await
        .expect_err("refused");
    assert!(matches!(refused, GauzyError::Blocked(_)), "{refused:?}");
    // The seller is told the host they typed, never the address it resolved
    // to — that address is the deployment's own network.
    let told = refused.to_string();
    assert!(told.contains("localhost"), "{told}");
    assert!(
        !told.contains("127.0.0.1") && !told.contains("::1"),
        "{told}"
    );
    // The control.
    let development = Transport::new(Reach::WITH_LOOPBACK).expect("a transport");
    let reached = Client::new(&url, &development)
        .expect("a client")
        .refresh(&token(&gauzy))
        .await
        .expect_err("TLS against plain http");
    assert!(!matches!(reached, GauzyError::Blocked(_)), "{reached:?}");
}

/// A reply that will not parse is named by its kind and position, never by
/// `serde_json`'s own sentence, which quotes the strings it met in the body. The control: that
/// sentence, for the same body, does carry the string — so the absence above is the client
/// withholding it, not the body lacking it.
#[tokio::test]
async fn a_reply_that_will_not_parse_is_named_never_quoted() {
    #[derive(Debug, serde::Deserialize)]
    #[expect(dead_code, reason = "the shape is what is being parsed against")]
    struct Page {
        items: Vec<serde_json::Value>,
    }
    let body = r#"{"items":"internal admin console: secret=42"}"#;
    let gauzy = fake().await;
    let client = client(&gauzy);
    let pair = client.refresh(&token(&gauzy)).await.expect("refresh");
    gauzy.inject(Injected::Raw(200, body.to_owned()));
    let error = client
        .employees(&pair.access, &gauzy.tenant_id(), &gauzy.organization_id())
        .await
        .expect_err("not Gauzy's shape");
    let told = error.to_string();
    assert!(matches!(error, GauzyError::Unreadable(_)), "{error:?}");
    assert!(!told.contains("secret=42"), "{told}");
    assert!(told.contains("line 1"), "{told}");
    // The control.
    let raw = serde_json::from_str::<Page>(body).expect_err("the same mismatch");
    assert!(raw.to_string().contains("secret=42"), "{raw}");
}
