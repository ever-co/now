// SPDX-License-Identifier: Apache-2.0
//! Framing is a property of every response, including errors and unknown paths.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "assertions in tests are the point"
)]

use axum::{Router, routing::get};
use ever_now_api::{AppState, deny_framing, router};
use ever_now_realtime::Hub;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};

async fn serve(app: Router) -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    address
}

async fn serve_api() -> std::net::SocketAddr {
    let mut state = AppState::new(Hub::new());
    state.require_auth = false;
    serve(router(state)).await
}

/// Reads only the response head, so the SSE case does not wait for an infinite body.
async fn response_head(address: std::net::SocketAddr, path: &str) -> String {
    let mut stream = tokio::net::TcpStream::connect(address)
        .await
        .expect("connect");
    stream
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .await
        .expect("write request");

    let mut reader = BufReader::new(stream);
    let mut head = String::new();
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line).await.expect("read header");
        if read == 0 || line == "\r\n" {
            break;
        }
        head.push_str(&line);
    }
    head.to_ascii_lowercase()
}

fn assert_denied(path: &str, head: &str) {
    assert!(
        head.contains("x-frame-options: deny"),
        "{path} must carry legacy framing denial:\n{head}"
    );
    assert!(
        head.contains("content-security-policy: frame-ancestors 'none'"),
        "{path} must carry modern framing denial:\n{head}"
    );
}

#[tokio::test]
async fn every_api_response_denies_framing_including_errors_and_fallbacks() {
    let address = serve_api().await;
    for path in [
        "/healthz",
        "/v1/my/wallet",
        "/v1/sellers/alice/bids",
        "/og/alice.png",
        "/badge/alice.svg",
        "/rt/sse?topics=board:today",
        "/nothing/here/at/all",
    ] {
        assert_denied(path, &response_head(address, path).await);
    }
}

#[tokio::test]
async fn a_handler_cannot_override_the_global_denial() {
    let hostile = Router::new().route(
        "/hostile",
        get(|| async {
            (
                [
                    (axum::http::header::X_FRAME_OPTIONS, "ALLOWALL"),
                    (
                        axum::http::header::CONTENT_SECURITY_POLICY,
                        "frame-ancestors *",
                    ),
                ],
                "frame me",
            )
        }),
    );

    let bare = response_head(serve(hostile.clone()).await, "/hostile").await;
    assert!(
        bare.contains("x-frame-options: allowall") && bare.contains("frame-ancestors *"),
        "the control must prove the handler was permissive:\n{bare}"
    );

    let guarded = response_head(serve(deny_framing(hostile)).await, "/hostile").await;
    assert_denied("/hostile", &guarded);
    assert!(
        !guarded.contains("allowall") && !guarded.contains("frame-ancestors *"),
        "the global policy must override, not merely add to, the hostile policy:\n{guarded}"
    );
}
