// SPDX-License-Identifier: Apache-2.0
//! `ever-now-admin import-roster` — list a provider's roster as staff (spec 045).
//!
//! The import itself is `ever_now_api::roster`; this is what the binary adds around it: the file,
//! the process's own composition (database, moderation screen, object store — each read from the
//! environment the API in the same pod reads), and the HTTP client pictures are fetched with.
//!
//! # Run it where the API runs
//!
//! ```text
//! kubectl exec -i -n <namespace> deploy/ever-now-api -- \
//!   ever-now-admin import-roster --file - --owner-email <owner> --dry-run < deploy/rosters/example.json
//! ```
//!
//! The pod has the database URL, the moderation key and the object store's settings, so the screen
//! that judges a card and the bucket that takes a picture are the ones the API serves with. The
//! command applies no migration: the API applied this image's at boot, and a command that could
//! migrate would let a newer binary change the schema under an older server.

use core::future::Future;
use core::pin::Pin;
use std::sync::Arc;

use ever_now_api::AppState;
use ever_now_api::roster::{self, Roster, run};
use ever_now_moderation_api::ModerationScreen;
use sha2::{Digest as _, Sha256};

/// What the command was given.
#[derive(Debug, Clone)]
pub struct Args {
    /// The roster file's path, or `-` for standard input.
    pub file: String,
    /// The workspace owner's e-mail.
    pub owner_email: String,
    /// Compare and report; write nothing.
    pub dry_run: bool,
    /// The hosts pictures may be fetched from; empty means the defaults.
    pub avatar_hosts: Vec<String>,
    /// Pause (`true`) or resume (`false`) every listing; `None` leaves a pause as it stands.
    pub pause: Option<bool>,
    /// `--staff-approve` with its `--approved-by` note: approve, as staff, the roster's lines the
    /// screen holds or cannot answer for. `None` leaves them to the staff console.
    pub staff_approve: Option<String>,
}

/// The roster's text: a file, or standard input for `-` (how a roster reaches a pod).
///
/// # Errors
/// The sentence naming the file that could not be read.
pub fn read_roster(file: &str) -> Result<String, String> {
    if file == "-" {
        return std::io::read_to_string(std::io::stdin())
            .map_err(|error| format!("the roster could not be read from standard input: {error}"));
    }
    std::fs::read_to_string(file).map_err(|error| format!("`{file}` could not be read: {error}"))
}

/// The SHA-256 of the roster as it was read, in hex — what the audit trail names a run by.
#[must_use]
pub fn digest(text: &str) -> String {
    use core::fmt::Write as _;
    Sha256::digest(text.as_bytes())
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

/// Whether the database is on this machine. The loopback moderation door is tied to it, the way
/// the server ties the same door to a loopback bind.
fn database_is_loopback(database_url: &str) -> bool {
    // Read as text and then as an address: `postgres` is not one of the schemes whose host the URL
    // standard parses as an IP, so `127.0.0.1` arrives here as a name.
    url::Url::parse(database_url).is_ok_and(|url| {
        url.host_str().is_some_and(|host| {
            let host = host.trim_start_matches('[').trim_end_matches(']');
            host == "localhost"
                || host
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|address| address.is_loopback())
        })
    })
}

type Screen = Option<Arc<dyn ModerationScreen>>;

/// The screen this run judges cards with: the one the API in this pod composed, or — against a
/// database on this machine only — the server's own development door, which passes everything.
///
/// # Errors
/// `EVER_NOW_MODERATION_ALLOW_ALL` set to anything but `1`, or set for a database that is not on
/// loopback: AUP §8.1 is not something an import may switch off for a database people can reach.
fn choose_screen(
    built: Screen,
    policy_version: Option<String>,
    database_url: &str,
) -> Result<(Screen, Option<String>), String> {
    let allow_all = ever_now_api::moderation_door_from_config(
        std::env::var("EVER_NOW_MODERATION_ALLOW_ALL")
            .ok()
            .as_deref(),
    )?;
    if !allow_all {
        return Ok((built, policy_version));
    }
    if !database_is_loopback(database_url) {
        return Err(
            "EVER_NOW_MODERATION_ALLOW_ALL=1 publishes every line of every card unscreened, and \
             this database is not on this machine. Unset it."
                .to_owned(),
        );
    }
    Ok((
        Some(Arc::new(ever_now_moderation_api::fake::FixedScreen::pass())),
        Some("(allow-all door)".to_owned()),
    ))
}

/// The state the import runs against, composed the way the server composes its own.
///
/// # Errors
/// A money scope, moderation door or object store this environment states wrongly, or a database
/// that does not answer.
pub async fn compose(database_url: &str) -> Result<AppState, String> {
    let composition = ever_now_api::plugins::build().map_err(|error| error.to_string())?;
    let scope = ever_now_plugin_host::MoneyScope::from_env().map_err(|error| error.to_string())?;
    let (screen, policy_version) =
        choose_screen(composition.screen, composition.policy_version, database_url)?;
    let pool = ever_now_db::connect(database_url, 4)
        .await
        .map_err(|error| error.to_string())?;
    let mut state = AppState::new(ever_now_realtime::Hub::new())
        .with_pool(pool)
        .with_money_scope(scope)
        .with_screen(screen, policy_version);
    if let Some(store) = ever_now_api::avatars::object_store_from_env()? {
        state = state.with_storage(store);
    }
    attach_rail(state)
}

/// The payment rail this environment names, composed the way the server composes its own, so the
/// import reads an account's payee route from the store the API writes it to. `--resume` puts a
/// listing on sale only for an account that has one, and is refused in a process with no rail.
///
/// An unnamed rail is not an error here either: every other part of an import needs none.
///
/// # Errors
/// When `EVER_NOW_RAIL` names a rail this build cannot compose.
pub(crate) fn attach_rail(mut state: AppState) -> Result<AppState, String> {
    let configured = ever_now_plugin_host::configured_rail().map_err(|error| error.to_string())?;
    if configured.is_none() {
        return Ok(state);
    }
    let demo_mode = std::env::var("EVER_NOW_DEMO_MODE").is_ok_and(|value| value == "1");
    let composed = ever_now_checkout::compose::build(
        configured.as_deref(),
        demo_mode,
        &state.money_scope,
        &state.web_url,
        state.pool.as_ref(),
    )?;
    // The rail's own scope, as the server takes it: it carries the linkage the rail's rows use.
    state.money_scope = composed.deps.scope.clone();
    Ok(state.with_checkout(composed.deps))
}

/// Fetches a roster's pictures over HTTPS. Never follows a redirect — the URL passed the host list
/// and a redirect's target has not — and never reads past the avatar cap.
#[derive(Debug, Clone)]
pub struct HttpImages {
    client: reqwest::Client,
}

impl HttpImages {
    /// Builds the client.
    ///
    /// # Errors
    /// When the TLS backend cannot be initialised.
    pub fn new() -> Result<Self, String> {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(20))
            .user_agent("ever-now-admin")
            .build()
            .map(|client| Self { client })
            .map_err(|error| error.to_string())
    }
}

impl run::ImageSource for HttpImages {
    fn fetch<'a>(
        &'a self,
        url: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, String>> + Send + 'a>> {
        Box::pin(async move {
            let cap = ever_now_api::avatars::AVATAR_POLICY.max_bytes;
            let mut response = self
                .client
                .get(url)
                // The formats an avatar may be; a resizer picks the smallest it can make of them.
                .header(reqwest::header::ACCEPT, "image/webp,image/png,image/jpeg")
                .send()
                .await
                .map_err(|error| error.without_url().to_string())?;
            if response.status() != reqwest::StatusCode::OK {
                return Err(format!("the host answered {}", response.status()));
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|error| error.without_url().to_string())?
            {
                if bytes.len() + chunk.len() > cap {
                    return Err(format!(
                        "the picture is larger than the {} KB an avatar may be",
                        cap / 1024
                    ));
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(bytes)
        })
    }
}

/// Runs the command and returns what it did.
///
/// # Errors
/// The sentence saying why nothing was done — an unreadable or rule-breaking roster, a composition
/// this environment states wrongly, or [`run::import`]'s own refusals.
pub async fn run(database_url: &str, args: &Args) -> Result<run::Report, String> {
    let text = read_roster(&args.file)?;
    let parsed = Roster::parse(&text)?;
    let avatar_hosts = if args.avatar_hosts.is_empty() {
        roster::DEFAULT_AVATAR_HOSTS
            .iter()
            .map(|host| (*host).to_owned())
            .collect()
    } else {
        args.avatar_hosts.clone()
    };
    let options = run::Options {
        owner_email: args.owner_email.clone(),
        dry_run: args.dry_run,
        avatar_hosts,
        digest: digest(&text),
        pause: args.pause,
        staff_approve: args.staff_approve.clone(),
    };
    // Judged before the database is asked for anything: a file that breaks a rule is refused the
    // same whether or not this process can reach a database.
    let problems = parsed.problems(&options.avatar_hosts);
    if !problems.is_empty() {
        return Err(format!(
            "the roster breaks {} rule(s):\n  {}",
            problems.len(),
            problems.join("\n  ")
        ));
    }
    let state = compose(database_url).await?;
    let images = HttpImages::new()?;
    run::import(&state, &parsed, &options, &images).await
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use ever_now_api::roster::run::ImageSource as _;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    use super::{HttpImages, database_is_loopback, digest};

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x00\x01";

    /// A host that serves four pictures the way a picture host can go wrong, and records every
    /// path it was asked for. Returns its origin and the record.
    async fn picture_host() -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        let origin = format!("http://{}", listener.local_addr().expect("an address"));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&asked);
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let record = Arc::clone(&record);
                tokio::spawn(async move {
                    let mut request = Vec::new();
                    let mut chunk = [0_u8; 1024];
                    while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                        match socket.read(&mut chunk).await {
                            Ok(read) if read > 0 => request.extend_from_slice(&chunk[..read]),
                            _ => return,
                        }
                    }
                    let head = String::from_utf8_lossy(&request);
                    let path = head.split(' ').nth(1).unwrap_or_default().to_owned();
                    record.lock().expect("the record").push(path.clone());
                    let (status, extra, body): (&str, &str, Vec<u8>) = match path.as_str() {
                        "/ok.png" => ("200 OK", "", PNG.to_vec()),
                        "/moved.png" => ("302 Found", "Location: /ok.png\r\n", Vec::new()),
                        // One byte over what an avatar may be.
                        "/big.png" => (
                            "200 OK",
                            "",
                            vec![0_u8; ever_now_api::avatars::AVATAR_POLICY.max_bytes + 1],
                        ),
                        _ => ("404 Not Found", "", b"no".to_vec()),
                    };
                    let head = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: image/png\r\nContent-Length: {}\r\n\
                         {extra}Connection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = socket.write_all(head.as_bytes()).await;
                    let _ = socket.write_all(&body).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        (origin, asked)
    }

    /// The picture client: it returns the bytes of a 200, and nothing else is a picture — not a
    /// redirect (whose target never passed the host list, and is never asked for), not another
    /// status, not a body past the avatar cap.
    #[tokio::test]
    async fn pictures_are_fetched_without_following_a_redirect_and_within_the_cap() {
        let (origin, asked) = picture_host().await;
        let images = HttpImages::new().expect("a client");

        // The control: a picture that is there is fetched, byte for byte.
        let fetched = images.fetch(&format!("{origin}/ok.png")).await;
        assert_eq!(fetched.as_deref(), Ok(PNG));
        asked.lock().expect("the record").clear();

        // A redirect is an answer, not a road: refused by its status, its target never requested.
        let moved = images
            .fetch(&format!("{origin}/moved.png"))
            .await
            .expect_err("a redirect is not a picture");
        assert!(moved.contains("302"), "{moved}");
        assert_eq!(
            *asked.lock().expect("the record"),
            ["/moved.png"],
            "the redirect's target was not followed"
        );

        let missing = images
            .fetch(&format!("{origin}/missing.png"))
            .await
            .expect_err("a 404 is not a picture");
        assert!(missing.contains("404"), "{missing}");
        assert!(
            !missing.contains(&origin),
            "a refusal does not repeat the address: {missing}"
        );

        let big = images
            .fetch(&format!("{origin}/big.png"))
            .await
            .expect_err("a body past the cap is not read to its end");
        assert!(big.contains("larger than the 512 KB"), "{big}");
    }

    #[test]
    fn the_moderation_door_opens_for_a_local_database_only() {
        for local in [
            "postgres://ever_now:ever_now@localhost:55440/ever_now",
            "postgres://ever_now:ever_now@127.0.0.1/ever_now",
            "postgres://ever_now:ever_now@[::1]:5432/ever_now",
        ] {
            assert!(database_is_loopback(local), "{local}");
        }
        for remote in [
            "postgres://ever_now:secret@pg-rw.example.svc:5432/ever_now",
            "postgres://ever_now:secret@10.0.4.17/ever_now",
            "postgres://ever_now:secret@localhost.example.test/ever_now",
            "not a url",
        ] {
            assert!(!database_is_loopback(remote), "{remote}");
        }
    }

    #[test]
    fn a_roster_is_named_by_its_sha256() {
        assert_eq!(
            digest("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
