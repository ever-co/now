// SPDX-License-Identifier: Apache-2.0
//! The staff second factor's cryptography: RFC 6238 codes, an encrypted seed, recovery codes.
//!
//! # Why this file exists at all, and what it costs
//!
//! D12's rationale is *"no passwords anywhere, by design: nothing to leak, nothing to reset"*, and
//! [`crate`] implements it literally — every secret column holds a SHA-256 of a 256-bit random
//! value, so a database dump yields nothing brute-forceable. **A TOTP seed breaks both halves**:
//! verification needs the plaintext, so it *is* something to leak, and a lost factor *is*
//! something to reset. D97 §1 says so itself and amends D12 in scope rather than overturning it,
//! naming the three compensations this module provides:
//!
//! 1. **encryption at rest with a key outside the database** ([`SeedKey`]),
//! 2. **recovery codes, stored hashed** ([`mint_recovery_code`], [`recovery_code_hash`]),
//! 3. **enrolment before effect** — which lives in [`crate::staff`], because it is a state rule
//!    rather than a cryptographic one.
//!
//! # Dependencies, and the one thing that is hand-written
//!
//! `hmac` and `sha1` were already in `Cargo.lock` (sqlx-postgres pulls them for SCRAM), so RFC 6238
//! costs no new dependency. Base32 for the provisioning URI **is** hand-written — thirty lines
//! against RFC 4648 §10's fixed vectors — for the same reason [`crate::hex`] is: a fixed
//! table-driven encoding whose correctness is decided by published test vectors is cheaper to
//! write than to justify as a dependency, and the vectors make "cheaper" checkable.

use chacha20poly1305::{
    KeyInit as _, XChaCha20Poly1305, XNonce,
    aead::{Aead as _, Payload},
};
use ever_now_core::{EverNowError, Result};
use hmac::{Mac as _, digest::CtOutput};
use rand::TryRngCore as _;
use subtle::ConstantTimeEq as _;

use crate::{hex, token_hash};

/// The TOTP time step, in seconds (RFC 6238's recommended default and every authenticator's).
pub const STEP_SECONDS: u64 = 30;

/// How many steps either side of "now" are accepted.
///
/// One, so three codes are live at any instant: the previous step, the current one and the next.
/// That covers a phone whose clock is a little off and a person who starts typing at second 29.
/// Two would double the guessing surface for a marginal usability gain, and the replay defence in
/// [`crate::staff`] is what stops this window becoming a 90-second replay window.
pub const SKEW_STEPS: u64 = 1;

/// Digits in a code. Six, because that is what every authenticator app renders.
pub const DIGITS: u32 = 6;

/// The seed length: 160 bits, matching HMAC-SHA-1's block-independent output size and RFC 4226's
/// recommendation.
pub const SEED_BYTES: usize = 20;

/// XChaCha20-Poly1305's nonce, minted fresh per write. Twenty-four random bytes is why there is no
/// nonce-reuse discipline to get wrong here.
const NONCE_BYTES: usize = 24;

/// How many recovery codes an enrolment mints (D99 §1).
pub const RECOVERY_CODE_COUNT: usize = 10;

/// Entropy per recovery code: 160 bits from the OS RNG.
///
/// This number is load-bearing for the schema, not a comfort setting. `account_recovery_code`
/// stores an **unsalted** SHA-256, justified — like every other secret column here — only by the
/// preimage being large and uniform. A short human-typeable code behind an unsalted hash would be
/// offline-brute-forceable from a dump, which is precisely the property D12's token discipline
/// exists to deny.
pub const RECOVERY_CODE_BYTES: usize = 20;

/// RFC 4648 §6's alphabet.
const BASE32_ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// Base32 (RFC 4648), **unpadded** — the form `otpauth://` URIs use.
#[must_use]
pub fn base32(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(5) * 8);
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;
    for byte in bytes {
        buffer = (buffer << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            let index = ((buffer >> bits) & 0b1_1111) as usize;
            out.push(char::from(BASE32_ALPHABET[index]));
        }
    }
    if bits > 0 {
        let index = ((buffer << (5 - bits)) & 0b1_1111) as usize;
        out.push(char::from(BASE32_ALPHABET[index]));
    }
    out
}

/// The time step a moment falls in.
#[must_use]
pub const fn step_at(unix_seconds: u64) -> u64 {
    unix_seconds / STEP_SECONDS
}

/// The RFC 6238 code for one seed at one step.
///
/// HMAC-SHA-1 with dynamic truncation (RFC 4226 §5.3), zero-padded to [`DIGITS`].
#[must_use]
pub fn code_at(seed: &[u8], step: u64) -> String {
    // `new_from_slice` only rejects a length HMAC cannot key, and HMAC accepts every length; the
    // fallback exists so this function can stay infallible rather than pushing an impossible error
    // into every caller.
    let Ok(mut mac) = hmac::Hmac::<sha1::Sha1>::new_from_slice(seed) else {
        return "0".repeat(DIGITS as usize);
    };
    mac.update(&step.to_be_bytes());
    let digest: CtOutput<hmac::Hmac<sha1::Sha1>> = mac.finalize();
    let bytes = digest.into_bytes();
    let offset = usize::from(bytes[bytes.len() - 1] & 0x0f);
    let truncated = (u32::from(bytes[offset] & 0x7f) << 24)
        | (u32::from(bytes[offset + 1]) << 16)
        | (u32::from(bytes[offset + 2]) << 8)
        | u32::from(bytes[offset + 3]);
    let modulus = 10_u32.pow(DIGITS);
    format!("{:0width$}", truncated % modulus, width = DIGITS as usize)
}

/// The step a submitted code matches, within [`SKEW_STEPS`], or `None`.
///
/// The comparison is constant-time. A timing oracle on a six-digit code is not the most likely
/// attack on this system, but it is free to remove and impossible to notice if it is left in.
#[must_use]
pub fn matching_step(seed: &[u8], submitted: &str, unix_seconds: u64) -> Option<u64> {
    let submitted = submitted.trim();
    if submitted.len() != DIGITS as usize || !submitted.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let current = step_at(unix_seconds);
    let first = current.saturating_sub(SKEW_STEPS);
    let mut matched = None;
    for step in first..=current.saturating_add(SKEW_STEPS) {
        // No early return: every candidate is compared so the loop's duration does not depend on
        // which step matched.
        if code_at(seed, step)
            .as_bytes()
            .ct_eq(submitted.as_bytes())
            .into()
        {
            matched = Some(step);
        }
    }
    matched
}

/// A fresh 160-bit seed.
///
/// # Errors
/// [`EverNowError::Internal`] if the OS random source fails — a seed from a failed fill would be
/// zeros, and a factor keyed on zeros is worse than no factor at all.
pub fn mint_seed() -> Result<[u8; SEED_BYTES]> {
    let mut seed = [0_u8; SEED_BYTES];
    rand::rngs::OsRng
        .try_fill_bytes(&mut seed)
        .map_err(|error| {
            EverNowError::internal(format!("the OS random source is unavailable: {error}"))
        })?;
    Ok(seed)
}

/// The `otpauth://` URI an authenticator app scans.
///
/// The label is percent-encoded because it is a mailbox, and `@` plus `+`-tags are routine in one.
#[must_use]
pub fn provisioning_uri(issuer: &str, label: &str, seed: &[u8]) -> String {
    let issuer_encoded = percent_encode(issuer);
    format!(
        "otpauth://totp/{issuer_encoded}:{}?secret={}&issuer={issuer_encoded}\
         &algorithm=SHA1&digits={DIGITS}&period={STEP_SECONDS}",
        percent_encode(label),
        base32(seed),
    )
}

/// Percent-encodes everything outside RFC 3986's unreserved set.
fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(*byte));
        } else {
            out.push('%');
            out.push_str(&hex(&[*byte]).to_uppercase());
        }
    }
    out
}

/// A fresh recovery code, grouped for typing: `XXXXXXXX-XXXXXXXX-XXXXXXXX-XXXXXXXX`.
///
/// # Errors
/// [`EverNowError::Internal`] if the OS random source fails.
pub fn mint_recovery_code() -> Result<String> {
    let mut bytes = [0_u8; RECOVERY_CODE_BYTES];
    rand::rngs::OsRng
        .try_fill_bytes(&mut bytes)
        .map_err(|error| {
            EverNowError::internal(format!("the OS random source is unavailable: {error}"))
        })?;
    let raw = base32(&bytes);
    Ok(raw
        .as_bytes()
        .chunks(8)
        .map(|chunk| String::from_utf8_lossy(chunk).into_owned())
        .collect::<Vec<_>>()
        .join("-"))
}

/// The stored form of a recovery code.
///
/// Normalises first — case and the grouping hyphens are presentation, and a person reading a code
/// off paper will type it in whatever shape they like. Without this, a correct code rejected for
/// its punctuation would send someone down the "my recovery codes do not work" path on the one day
/// they cannot afford it.
#[must_use]
pub fn recovery_code_hash(submitted: &str) -> String {
    token_hash(&normalise_recovery_code(submitted))
}

/// Strips grouping and case from a submitted recovery code.
#[must_use]
pub fn normalise_recovery_code(submitted: &str) -> String {
    submitted
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// The key that encrypts TOTP seeds at rest (D97 §1).
///
/// Held **outside the database**: it arrives as `EVER_NOW_TOTP_KEY`, is read once at boot, and never
/// reaches a column. That is the whole point — an attacker with the database has ciphertext and
/// nothing to open it with.
///
/// The AAD is the account id, so a ciphertext lifted from one row and pasted into another fails to
/// decrypt. An attacker who can write the database cannot move a factor they control onto an
/// account they do not, which is a materially different (and much harder) capability than reading
/// it.
pub struct SeedKey {
    cipher: XChaCha20Poly1305,
    id: String,
}

// The derive would print the key material. This one prints the key's public name and nothing else;
// the `Debug` of a secret is exactly how secrets reach logs.
impl core::fmt::Debug for SeedKey {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // `finish_non_exhaustive` rather than `finish`: the omitted field is the key itself, and
        // clippy is right that a reader should be told a `Debug` is hiding something. Here that is
        // the entire intent.
        formatter
            .debug_struct("SeedKey")
            .field("id", &self.id)
            .field("material", &"<redacted>")
            .finish_non_exhaustive()
    }
}

/// The environment variable carrying [`SeedKey`].
pub const KEY_ENV: &str = "EVER_NOW_TOTP_KEY";

impl SeedKey {
    /// Parses a base64 32-byte key.
    ///
    /// # Errors
    /// A message naming what is wrong with the value — never the value itself.
    pub fn from_base64(encoded: &str) -> core::result::Result<Self, String> {
        use base64::Engine as _;
        let material = base64::engine::general_purpose::STANDARD
            .decode(encoded.trim())
            .map_err(|_| format!("{KEY_ENV} is not valid base64"))?;
        if material.len() != 32 {
            return Err(format!(
                "{KEY_ENV} must decode to 32 bytes, got {}",
                material.len()
            ));
        }
        let cipher = XChaCha20Poly1305::new_from_slice(&material)
            .map_err(|_| format!("{KEY_ENV} is not a usable 32-byte key"))?;
        // The key's public name: a digest of the key under a fixed domain separator, so two
        // deployments can compare which key encrypted a row without either revealing it.
        let id = hex(&sha2::Sha256::digest_key_id(&material)[..8]);
        Ok(Self { cipher, id })
    }

    /// Reads the key from the environment. `Ok(None)` when it is simply not set.
    ///
    /// # Errors
    /// A message when the variable is present and malformed — a deployment that meant to configure
    /// a second factor and got the encoding wrong must find out at boot, not at first enrolment.
    pub fn from_env() -> core::result::Result<Option<Self>, String> {
        match std::env::var(KEY_ENV) {
            Err(_) => Ok(None),
            Ok(value) if value.trim().is_empty() => Ok(None),
            Ok(value) => Self::from_base64(&value).map(Some),
        }
    }

    /// Which key this is. Stored on every row it encrypts, which is what makes rotation a
    /// read-decrypt-write over a handful of rows rather than a redesign.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Encrypts a seed for one account. Returns `(ciphertext, nonce)`.
    ///
    /// # Errors
    /// [`EverNowError::Internal`] if the OS random source or the AEAD fails.
    pub fn seal(&self, account_id: &str, seed: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
        let mut nonce_bytes = [0_u8; NONCE_BYTES];
        rand::rngs::OsRng
            .try_fill_bytes(&mut nonce_bytes)
            .map_err(|error| {
                EverNowError::internal(format!("the OS random source is unavailable: {error}"))
            })?;
        let nonce = XNonce::from(nonce_bytes);
        let ciphertext = self
            .cipher
            .encrypt(
                &nonce,
                Payload {
                    msg: seed,
                    aad: account_id.as_bytes(),
                },
            )
            .map_err(|_| EverNowError::internal("sealing the TOTP seed failed"))?;
        Ok((ciphertext, nonce_bytes.to_vec()))
    }

    /// Decrypts a seed for one account.
    ///
    /// # Errors
    /// [`EverNowError::Internal`] when the ciphertext does not authenticate — which includes the case
    /// that matters: a row moved between accounts, because the account id is the AAD.
    pub fn open(&self, account_id: &str, ciphertext: &[u8], nonce: &[u8]) -> Result<Vec<u8>> {
        let nonce: [u8; NONCE_BYTES] = nonce
            .try_into()
            .map_err(|_| EverNowError::internal("the stored TOTP nonce is the wrong length"))?;
        self.cipher
            .decrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: ciphertext,
                    aad: account_id.as_bytes(),
                },
            )
            .map_err(|_| {
                EverNowError::internal(
                    "the stored TOTP seed did not authenticate for this account \
                     (wrong key, or a row moved between accounts)",
                )
            })
    }
}

/// A tiny shim so [`SeedKey::from_base64`] can name a domain-separated digest without pulling the
/// `Digest` trait into this module's public surface.
trait KeyId {
    fn digest_key_id(material: &[u8]) -> [u8; 32];
}

impl KeyId for sha2::Sha256 {
    fn digest_key_id(material: &[u8]) -> [u8; 32] {
        use sha2::Digest as _;
        let mut hasher = Self::new();
        hasher.update(b"ever-now-totp-key-id\x00");
        hasher.update(material);
        hasher.finalize().into()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        SeedKey, base32, code_at, matching_step, mint_recovery_code, mint_seed,
        normalise_recovery_code, provisioning_uri, recovery_code_hash, step_at,
    };

    /// RFC 4648 §10's vectors, minus the padding this encoder deliberately omits.
    #[test]
    fn base32_matches_rfc4648_section_10() {
        assert_eq!(base32(b""), "");
        assert_eq!(base32(b"f"), "MY");
        assert_eq!(base32(b"fo"), "MZXQ");
        assert_eq!(base32(b"foo"), "MZXW6");
        assert_eq!(base32(b"foob"), "MZXW6YQ");
        assert_eq!(base32(b"fooba"), "MZXW6YTB");
        assert_eq!(base32(b"foobar"), "MZXW6YTBOI");
    }

    /// RFC 6238 Appendix B, the SHA-1 rows. The published vectors are eight digits; a six-digit
    /// code is the same truncation modulo 10^6, so these are the last six of each.
    #[test]
    fn totp_matches_rfc6238_appendix_b() {
        let seed = b"12345678901234567890";
        for (unix, expected) in [
            (59_u64, "287082"),
            (1_111_111_109, "081804"),
            (1_111_111_111, "050471"),
            (1_234_567_890, "005924"),
            (2_000_000_000, "279037"),
            (20_000_000_000, "353130"),
        ] {
            assert_eq!(
                code_at(seed, step_at(unix)),
                expected,
                "RFC 6238 vector at T={unix}"
            );
        }
    }

    #[test]
    fn the_skew_window_is_exactly_three_steps_wide() {
        let seed = mint_seed().expect("seed");
        let now = 1_700_000_000_u64;
        let current = step_at(now);

        for offset in [-1_i64, 0, 1] {
            let step = current.wrapping_add_signed(offset);
            assert_eq!(
                matching_step(&seed, &code_at(&seed, step), now),
                Some(step),
                "step {offset:+} must be accepted"
            );
        }
        // The control the three assertions above need: an acceptor that accepted everything would
        // pass them.
        for offset in [-2_i64, 2, 100] {
            let step = current.wrapping_add_signed(offset);
            assert_eq!(
                matching_step(&seed, &code_at(&seed, step), now),
                None,
                "step {offset:+} is outside the window and must be refused"
            );
        }
        assert_eq!(matching_step(&seed, "12345", now), None, "too short");
        assert_eq!(matching_step(&seed, "abcdef", now), None, "not digits");
        assert_eq!(matching_step(&seed, "", now), None, "empty");
    }

    #[test]
    fn a_sealed_seed_cannot_be_moved_to_another_account() {
        let key = SeedKey::from_base64(&base64_of([7_u8; 32])).expect("key");
        let seed = mint_seed().expect("seed");
        let (ciphertext, nonce) = key.seal("account-a", &seed).expect("seal");

        // The control: it opens for the account it was sealed for.
        assert_eq!(
            key.open("account-a", &ciphertext, &nonce).expect("open"),
            seed.to_vec(),
            "a seed must open for its own account"
        );
        assert!(
            key.open("account-b", &ciphertext, &nonce).is_err(),
            "the account id is the AAD; a row moved between accounts must not authenticate"
        );

        // And a different key cannot open it either.
        let other = SeedKey::from_base64(&base64_of([9_u8; 32])).expect("key");
        assert!(other.open("account-a", &ciphertext, &nonce).is_err());
        assert_ne!(key.id(), other.id(), "two keys must have two names");
    }

    #[test]
    fn the_key_never_appears_in_its_own_debug_output() {
        let material = [42_u8; 32];
        let key = SeedKey::from_base64(&base64_of(material)).expect("key");
        let rendered = format!("{key:?}");
        assert!(rendered.contains("redacted"), "got: {rendered}");
        assert!(
            !rendered.contains(&base64_of(material)),
            "the key material must never render"
        );
        assert!(!rendered.contains("42, 42"), "got: {rendered}");
    }

    #[test]
    fn a_malformed_key_is_refused_without_echoing_it() {
        for bad in ["", "not base64!!", "c2hvcnQ="] {
            let error = SeedKey::from_base64(bad).expect_err("must refuse");
            assert!(error.contains("EVER_NOW_TOTP_KEY"), "got: {error}");
            if !bad.is_empty() {
                assert!(
                    !error.contains(bad),
                    "the value must not be echoed: {error}"
                );
            }
        }
    }

    #[test]
    fn recovery_codes_are_long_random_and_stored_only_as_hashes() {
        let a = mint_recovery_code().expect("code");
        let b = mint_recovery_code().expect("code");
        assert_ne!(a, b, "two mints must never collide");
        assert_eq!(
            normalise_recovery_code(&a).len(),
            32,
            "160 bits base32-encoded is 32 characters"
        );
        assert_ne!(
            recovery_code_hash(&a),
            a,
            "the stored form is never the raw form"
        );
        assert_eq!(
            recovery_code_hash(&a),
            recovery_code_hash(&a.to_lowercase().replace('-', " ")),
            "case and grouping are presentation, not identity"
        );
        assert_ne!(recovery_code_hash(&a), recovery_code_hash(&b));
    }

    #[test]
    fn the_provisioning_uri_carries_the_seed_and_escapes_the_mailbox() {
        let seed = b"12345678901234567890";
        let uri = provisioning_uri("Ever Now admin", "owner+staff@ever.co", seed);
        assert!(uri.starts_with("otpauth://totp/"), "got: {uri}");
        assert!(
            uri.contains(&format!("secret={}", base32(seed))),
            "got: {uri}"
        );
        assert!(uri.contains("digits=6"), "got: {uri}");
        assert!(uri.contains("period=30"), "got: {uri}");
        assert!(uri.contains("algorithm=SHA1"), "got: {uri}");
        assert!(!uri.contains('@'), "the mailbox must be escaped: {uri}");
        assert!(!uri.contains(' '), "the issuer must be escaped: {uri}");
        assert!(uri.contains("%40"), "got: {uri}");
    }

    fn base64_of(material: [u8; 32]) -> String {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.encode(material)
    }
}
