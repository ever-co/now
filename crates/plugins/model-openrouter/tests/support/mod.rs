// SPDX-License-Identifier: Apache-2.0
//! A fake `OpenRouter`, shared by this crate's integration tests.
//!
//! It lives here rather than in the library's unit tests because `log_targets.rs` must run in a test
//! binary of its own (that file says why). `deadline.rs` shares it so the fake exists once.

use core::time::Duration;
use std::sync::{Arc, Mutex, PoisonError};

use ever_now_plugin_model_openrouter::OpenRouterGateway;
use serde_json::Value;

/// A fake `OpenRouter` that answers every call with one status and body, after a delay.
///
/// On its own OS thread with its own runtime, for the reason `crates/api/tests/moderation_gate.rs`
/// gives: a fake that shares the test's runtime answers only when the test yields, so a busy
/// machine reads as a timeout, and a deadline test would pass or fail for a reason that has
/// nothing to do with the gateway.
pub(crate) struct FakeOpenRouter {
    base_url: String,
    bodies: Arc<Mutex<Vec<Value>>>,
    _stop: tokio::sync::oneshot::Sender<()>,
}

/// When the two halves of an answer are sent.
#[derive(Debug, Clone, Copy)]
struct Delivery {
    /// From the request to the first half.
    delay: Duration,
    /// From the first half to the second; `None` closes the connection instead of sending it.
    pause: Option<Duration>,
}

impl FakeOpenRouter {
    pub(crate) fn start(status: u16, answer: &Value, delay: Duration) -> Self {
        let pause = Some(Duration::ZERO);
        Self::delivering(status, answer, Delivery { delay, pause })
    }

    /// Sends the first half of the answer at once, and the rest after `pause` or never.
    #[allow(
        dead_code,
        reason = "each test binary compiles this module, and one of them uses it"
    )]
    pub(crate) fn start_halfway(answer: &Value, pause: Option<Duration>) -> Self {
        let delay = Duration::ZERO;
        Self::delivering(200, answer, Delivery { delay, pause })
    }

    fn delivering(status: u16, answer: &Value, delivery: Delivery) -> Self {
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&bodies);
        let answer = Arc::new(answer.to_string());
        let (stop, mut stopped) = tokio::sync::oneshot::channel::<()>();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("a runtime");
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                    .await
                    .expect("a loopback port");
                ready_tx
                    .send(listener.local_addr().expect("an address"))
                    .expect("the test is waiting for the address");
                loop {
                    tokio::select! {
                        _ = &mut stopped => break,
                        accepted = listener.accept() => {
                            if let Ok((socket, _)) = accepted {
                                tokio::spawn(answer_one(
                                    socket,
                                    status,
                                    Arc::clone(&answer),
                                    delivery,
                                    Arc::clone(&recorded),
                                ));
                            }
                        }
                    }
                }
            });
        });
        // Blocking on the bound address rather than racing it: a client that connects before
        // the listener exists gets a refused connection, which reads as a transport failure.
        let addr = ready_rx.recv().expect("the fake binds");
        Self {
            base_url: format!("http://{addr}"),
            bodies,
            _stop: stop,
        }
    }

    pub(crate) fn gateway(&self) -> OpenRouterGateway {
        OpenRouterGateway::new(&self.base_url, "test-key").expect("a client")
    }

    /// Every JSON body the fake received, in arrival order.
    pub(crate) fn bodies(&self) -> Vec<Value> {
        self.bodies
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// Reads one HTTP/1.1 request, records its JSON body, waits, and answers.
async fn answer_one(
    mut socket: tokio::net::TcpStream,
    status: u16,
    answer: Arc<String>,
    delivery: Delivery,
    recorded: Arc<Mutex<Vec<Value>>>,
) {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let mut received = Vec::new();
    let mut chunk = [0_u8; 4096];
    let body_start = loop {
        match socket.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(read) => received.extend_from_slice(&chunk[..read]),
        }
        if let Some(end) = received.windows(4).position(|window| window == b"\r\n\r\n") {
            break end + 4;
        }
    };
    let head = String::from_utf8_lossy(&received[..body_start]).to_ascii_lowercase();
    let length = head
        .lines()
        .find_map(|line| line.strip_prefix("content-length:"))
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    while received.len() < body_start + length {
        match socket.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(read) => received.extend_from_slice(&chunk[..read]),
        }
    }
    if let Ok(body) = serde_json::from_slice(&received[body_start..body_start + length]) {
        recorded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(body);
    }
    tokio::time::sleep(delivery.delay).await;
    let response = format!(
        "HTTP/1.1 {status} FAKE\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\
         connection: close\r\n\r\n{answer}",
        answer.len()
    );
    let (first, rest) = response.split_at(response.len() - answer.len() / 2);
    // The client may already have given up; a failed write is that, not a test failure.
    let _ = socket.write_all(first.as_bytes()).await;
    if let Some(pause) = delivery.pause {
        tokio::time::sleep(pause).await;
        let _ = socket.write_all(rest.as_bytes()).await;
    }
    let _ = socket.shutdown().await;
}
