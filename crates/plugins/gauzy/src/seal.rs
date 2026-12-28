// SPDX-License-Identifier: Apache-2.0
//! The connector user's Gauzy credential, sealed at rest (spec 041 FR-002).
//!
//! The same scheme as the staff second factor (`ever_now_auth::totp::SeedKey`, D97 §1), under its
//! own key: XChaCha20-Poly1305 with a fresh 24-byte random nonce per write, the key held **outside
//! the database** (`EVER_NOW_GAUZY_SECRET_KEY`, base64 of 32 bytes), and the connection id as the
//! associated data — so a ciphertext lifted from one connection and pasted into another fails to
//! open, and somebody who can write the database cannot point a seller's feed at a token they
//! control by moving a row.
//!
//! A separate key from `EVER_NOW_TOTP_KEY` on purpose: the two secrets have different owners and
//! different blast radii, and one leaked key should open one of them.
//!
//! Without the key the plugin stores nothing and uses nothing: connecting is refused with a
//! sentence naming the variable ([`missing_key_sentence`]), and the writer stays idle.

use chacha20poly1305::{
    KeyInit as _, XChaCha20Poly1305, XNonce,
    aead::{Aead as _, Payload},
};
use ever_now_core::{EverNowError, Result};
use ever_now_gauzy_client::Secret;
use rand::TryRngCore as _;
use sha2::Digest as _;

/// The environment variable carrying [`CredentialKey`].
pub const KEY_ENV: &str = "EVER_NOW_GAUZY_SECRET_KEY";
/// The key being rotated OUT, accepted for opening only: a credential it sealed is re-sealed under
/// [`KEY_ENV`] the first time it is used, so a rotation needs no downtime and no reconnect.
pub const PREVIOUS_KEY_ENV: &str = "EVER_NOW_GAUZY_SECRET_KEY_PREVIOUS";

const NONCE_BYTES: usize = 24;

/// The refusal a connect gets on a deployment without the key (US1.3).
#[must_use]
pub fn missing_key_sentence() -> String {
    format!(
        "this deployment has no {KEY_ENV}, so a Gauzy credential cannot be stored encrypted and \
         connecting is refused. The operator sets {KEY_ENV} (base64 of 32 random bytes) and \
         restarts the API and the worker."
    )
}

/// The key that seals Gauzy credentials.
pub struct CredentialKey {
    cipher: XChaCha20Poly1305,
    id: String,
}

// The derive would print the key. This prints the key's public name and nothing else.
impl core::fmt::Debug for CredentialKey {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("CredentialKey")
            .field("id", &self.id)
            .field("material", &"<redacted>")
            .finish_non_exhaustive()
    }
}

impl CredentialKey {
    /// Parses a base64 32-byte key.
    ///
    /// # Errors
    /// A message naming what is wrong with the value — never the value itself.
    pub fn from_base64(encoded: &str) -> core::result::Result<Self, String> {
        Self::from_base64_named(encoded, KEY_ENV)
    }

    /// [`Self::from_base64`], with refusals naming `name` (the current or the previous key).
    ///
    /// # Errors
    /// As [`Self::from_base64`].
    pub fn from_base64_named(encoded: &str, name: &str) -> core::result::Result<Self, String> {
        use base64::Engine as _;
        let material = base64::engine::general_purpose::STANDARD
            .decode(encoded.trim())
            .map_err(|_| format!("{name} is not valid base64"))?;
        if material.len() != 32 {
            return Err(format!(
                "{name} must decode to 32 bytes, got {}",
                material.len()
            ));
        }
        let cipher = XChaCha20Poly1305::new_from_slice(&material)
            .map_err(|_| format!("{name} is not a usable 32-byte key"))?;
        // The key's public name: a domain-separated digest, so two deployments can tell which key
        // sealed a row without either revealing it.
        let mut hasher = sha2::Sha256::new();
        hasher.update(b"ever-now-gauzy-key-id\x00");
        hasher.update(&material);
        let digest = hasher.finalize();
        let id = digest[..8].iter().fold(String::new(), |mut id, byte| {
            use core::fmt::Write as _;
            let _ = write!(id, "{byte:02x}");
            id
        });
        Ok(Self { cipher, id })
    }

    /// Reads the key from the environment. `Ok(None)` when it is not set.
    ///
    /// # Errors
    /// A message when the variable is present and malformed — found at boot, not at first connect.
    pub fn from_env() -> core::result::Result<Option<Self>, String> {
        match std::env::var(KEY_ENV) {
            Err(_) => Ok(None),
            Ok(value) if value.trim().is_empty() => Ok(None),
            Ok(value) => Self::from_base64(&value).map(Some),
        }
    }

    /// Which key this is, stored beside every row it seals.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Seals a credential for one connection. Returns `(ciphertext, nonce)`.
    ///
    /// # Errors
    /// [`EverNowError::Internal`] if the OS random source or the AEAD fails.
    pub fn seal(&self, connection_id: &str, credential: &str) -> Result<(Vec<u8>, Vec<u8>)> {
        let mut nonce_bytes = [0_u8; NONCE_BYTES];
        rand::rngs::OsRng
            .try_fill_bytes(&mut nonce_bytes)
            .map_err(|error| {
                EverNowError::internal(format!("the OS random source is unavailable: {error}"))
            })?;
        let ciphertext = self
            .cipher
            .encrypt(
                &XNonce::from(nonce_bytes),
                Payload {
                    msg: credential.as_bytes(),
                    aad: connection_id.as_bytes(),
                },
            )
            .map_err(|_| EverNowError::internal("sealing the Gauzy credential failed"))?;
        Ok((ciphertext, nonce_bytes.to_vec()))
    }

    /// Opens a connection's credential.
    ///
    /// # Errors
    /// [`EverNowError::Internal`] when the ciphertext does not authenticate — a different key, or a
    /// row moved between connections (the connection id is the AAD).
    pub fn open(&self, connection_id: &str, ciphertext: &[u8], nonce: &[u8]) -> Result<String> {
        let nonce: [u8; NONCE_BYTES] = nonce
            .try_into()
            .map_err(|_| EverNowError::internal("the stored Gauzy nonce is the wrong length"))?;
        let plain = self
            .cipher
            .decrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: ciphertext,
                    aad: connection_id.as_bytes(),
                },
            )
            .map_err(|_| {
                EverNowError::internal(
                    "the stored Gauzy credential did not authenticate for this connection \
                     (wrong key, or a row moved between connections)",
                )
            })?;
        String::from_utf8(plain)
            .map_err(|_| EverNowError::internal("the stored Gauzy credential is not text"))
    }
}

/// The keys a deployment holds: the one that seals, and the one being rotated out.
#[derive(Debug, Clone)]
pub struct Keys {
    /// Seals every write, opens what it sealed.
    pub current: std::sync::Arc<CredentialKey>,
    /// Opens what it sealed, until those credentials have been re-sealed.
    pub previous: Option<std::sync::Arc<CredentialKey>>,
}

/// A credential opened, and whether it must be re-sealed under the current key.
///
/// The plaintext is a [`Secret`], so this struct's `Debug` — derived, and so one `{:?}` away from
/// a log line — prints a placeholder where the token would be.
#[derive(Debug)]
pub struct Opened {
    /// The credential.
    pub credential: Secret,
    /// It was sealed under the previous key.
    pub reseal: bool,
}

impl Keys {
    /// One key, no rotation in progress.
    #[must_use]
    pub fn single(current: CredentialKey) -> Self {
        Self {
            current: std::sync::Arc::new(current),
            previous: None,
        }
    }

    /// Opens a credential sealed under `key_id`, with whichever key that is.
    ///
    /// # Errors
    /// A sentence for the console when no key this deployment holds sealed it (the key was changed
    /// without keeping the old one as [`PREVIOUS_KEY_ENV`]), or when it does not authenticate.
    pub fn open(
        &self,
        connection_id: &str,
        key_id: &str,
        ciphertext: &[u8],
        nonce: &[u8],
    ) -> core::result::Result<Opened, String> {
        let (key, reseal) = if key_id == self.current.id() {
            (&self.current, false)
        } else if let Some(previous) = self.previous.as_ref().filter(|key| key.id() == key_id) {
            (previous, true)
        } else {
            return Err(format!(
                "the stored Gauzy credential was sealed under a {KEY_ENV} this deployment no longer \
                 holds (key {key_id}). Connect again, or keep the old key as {PREVIOUS_KEY_ENV} \
                 while the credentials are re-sealed."
            ));
        };
        let credential = key.open(connection_id, ciphertext, nonce).map_err(|_| {
            "the stored Gauzy credential does not open under this deployment's key; connect again"
                .to_owned()
        })?;
        Ok(Opened {
            credential: Secret::new(credential),
            reseal,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{CredentialKey, KEY_ENV, missing_key_sentence};

    fn key(byte: u8) -> CredentialKey {
        use base64::Engine as _;
        CredentialKey::from_base64(&base64::engine::general_purpose::STANDARD.encode([byte; 32]))
            .expect("a 32-byte key")
    }

    #[test]
    fn a_sealed_credential_opens_for_its_own_connection_only() {
        let key = key(7);
        let (ciphertext, nonce) = key.seal("conn-a", "refresh-token-value").expect("seal");
        assert!(
            !ciphertext
                .windows(b"refresh-token-value".len())
                .any(|window| window == b"refresh-token-value"),
            "the ciphertext must not carry the token"
        );
        assert_eq!(
            key.open("conn-a", &ciphertext, &nonce).expect("open"),
            "refresh-token-value"
        );
        // The row moved to another connection: the AAD no longer matches.
        assert!(key.open("conn-b", &ciphertext, &nonce).is_err());
        // Another deployment's key.
        assert!(super::CredentialKey::open(&self::key(8), "conn-a", &ciphertext, &nonce).is_err());
    }

    #[test]
    fn an_opened_credential_never_prints() {
        let keys = super::Keys::single(key(7));
        let (ciphertext, nonce) = keys
            .current
            .seal("conn-a", "plaintext-refresh-token")
            .expect("seal");
        let opened = keys
            .open("conn-a", keys.current.id(), &ciphertext, &nonce)
            .expect("open");
        let printed = format!("{opened:?}");
        assert!(!printed.contains("plaintext-refresh-token"), "{printed}");
        // The control: the plaintext is really inside.
        assert_eq!(opened.credential.expose(), "plaintext-refresh-token");
    }

    #[test]
    fn the_key_never_prints_and_a_bad_value_is_named_not_echoed() {
        let printed = format!("{:?}", key(7));
        assert!(printed.contains("<redacted>"), "{printed}");
        let refused = CredentialKey::from_base64("c2hvcnQ=").expect_err("too short");
        assert!(
            refused.contains(KEY_ENV) && !refused.contains("c2hvcnQ="),
            "{refused}"
        );
        assert!(missing_key_sentence().contains(KEY_ENV));
    }
}
